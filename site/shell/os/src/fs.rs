//! Files, in memory. The page puts the first ones there (`write`), and follows them (`on_change`).
use crate::time::SystemTime;
use ::std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    task::Waker,
};

use crate::net::{UnixStream, Waits};

pub const HOME: &str = "/home/you";

#[derive(Clone)]
struct Node {
    /// None for a folder.
    bytes: Option<Rc<Vec<u8>>>,
    modified: SystemTime,
    ino: u64,
}

type Watcher = Rc<dyn Fn(&Path)>;

#[derive(Default)]
struct Disk {
    nodes: BTreeMap<PathBuf, Node>,
    made: u64,
    watchers: Vec<Watcher>,
}

thread_local! {
    static DISK: RefCell<Disk> = RefCell::default();
}

fn disk<T>(f: impl FnOnce(&mut Disk) -> T) -> T {
    DISK.with_borrow_mut(f)
}

impl Disk {
    fn put(&mut self, path: &Path, bytes: Option<Vec<u8>>) {
        let now = SystemTime::now();
        self.made += 1;
        let ino = self.nodes.get(path).map_or(self.made, |n| n.ino);
        self.nodes.insert(path.into(), Node { bytes: bytes.map(Rc::new), modified: now, ino });
        self.touch(path);
    }

    /// The folder a file came to or left is new too.
    fn touch(&mut self, path: &Path) {
        if let Some(folder) = path.parent() {
            match self.nodes.get_mut(folder) {
                Some(node) => node.modified = SystemTime::now(),
                None => self.put(folder, None),
            }
        }
    }
}

fn missing() -> io::Error {
    io::ErrorKind::NotFound.into()
}

fn node(path: &Path) -> io::Result<Node> {
    disk(|d| d.nodes.get(path).cloned()).ok_or_else(missing)
}

fn tell(path: &Path) {
    let watchers = disk(|d| d.watchers.clone());
    watchers.iter().for_each(|w| w(path));
}

/// Calls `f` with each file that comes, changes or goes.
pub fn on_change(f: impl Fn(&Path) + 'static) {
    disk(|d| d.watchers.push(Rc::new(f)));
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    disk(|d| d.put(path.as_ref(), Some(bytes.as_ref().to_vec())));
    tell(path.as_ref());
    Ok(())
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    node(path.as_ref())?.bytes.map(|b| b.to_vec()).ok_or_else(|| io::ErrorKind::IsADirectory.into())
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    if node(path.as_ref()).is_err() {
        disk(|d| d.put(path.as_ref(), None));
    }
    Ok(())
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    disk(|d| {
        d.nodes.remove(path.as_ref()).ok_or_else(missing)?;
        d.touch(path.as_ref());
        Ok::<_, io::Error>(())
    })?;
    tell(path.as_ref());
    Ok(())
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    write(to, read(&from)?)?;
    remove_file(from)
}

/// Nothing here is a link.
pub fn read_link(_: impl AsRef<Path>) -> io::Result<PathBuf> {
    Err(io::ErrorKind::InvalidInput.into())
}

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    node(path.as_ref()).map(|_| path.as_ref().into())
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let node = node(path.as_ref())?;
    Ok(Metadata { len: node.bytes.map(|b| b.len() as u64), modified: node.modified, ino: node.ino })
}

pub fn set_permissions(_: impl AsRef<Path>, _: Permissions) -> io::Result<()> {
    Ok(())
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let folder = path.as_ref();
    if !metadata(folder)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let inside = disk(|d| d.nodes.keys().filter(|p| p.parent() == Some(folder)).cloned().collect::<Vec<_>>());
    Ok(ReadDir(inside.into_iter()))
}

#[derive(Clone)]
pub struct Metadata {
    len: Option<u64>,
    modified: SystemTime,
    pub(crate) ino: u64,
}

impl Metadata {
    pub fn is_dir(&self) -> bool {
        self.len.is_none()
    }
    pub fn is_file(&self) -> bool {
        self.len.is_some()
    }
    pub fn len(&self) -> u64 {
        self.len.unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(self.modified)
    }
    pub fn permissions(&self) -> Permissions {
        Permissions
    }
    pub fn file_type(&self) -> FileType {
        FileType
    }
}

pub struct FileType;

#[derive(Clone)]
pub struct Permissions;

pub struct ReadDir(::std::vec::IntoIter<PathBuf>);

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|p| Ok(DirEntry(p)))
    }
}

pub struct DirEntry(PathBuf);

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.0.clone()
    }
    pub fn file_name(&self) -> OsString {
        self.0.file_name().map(OsStr::to_os_string).unwrap_or_default()
    }
}

#[derive(Default)]
pub struct DirBuilder;

impl DirBuilder {
    pub fn new() -> DirBuilder {
        DirBuilder
    }
    pub fn recursive(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn create(&self, path: impl AsRef<Path>) -> io::Result<()> {
        create_dir_all(path)
    }
}

/// A file being read, or written: that shows once it is flushed or let go. A device is a stream.
pub struct File {
    path: PathBuf,
    bytes: Vec<u8>,
    at: usize,
    dirty: bool,
    stream: Option<UnixStream>,
}

impl From<UnixStream> for File {
    fn from(stream: UnixStream) -> File {
        let mut file = File::at("");
        file.stream = Some(stream);
        file
    }
}

impl File {
    fn at(path: impl AsRef<Path>) -> File {
        File { path: path.as_ref().into(), bytes: Vec::new(), at: 0, dirty: false, stream: None }
    }

    pub fn open(path: impl AsRef<Path>) -> io::Result<File> {
        if let Ok(device) = UnixStream::connect(&path) {
            return Ok(device.into());
        }
        let bytes = read(&path)?;
        let mut file = File::at(path);
        file.bytes = bytes;
        Ok(file)
    }
    pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
        if let Ok(device) = UnixStream::connect(&path) {
            return Ok(device.into());
        }
        let mut file = File::at(path);
        file.dirty = true;
        Ok(file)
    }
    pub fn options() -> OpenOptions {
        OpenOptions::new()
    }
    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata { len: Some(self.bytes.len() as u64), modified: SystemTime::now(), ino: 0 })
    }
    pub fn set_permissions(&self, _: Permissions) -> io::Result<()> {
        Ok(())
    }
    pub fn sync_all(&self) -> io::Result<()> {
        Ok(())
    }
}

/// As an `Async` reads a device.
impl Read for &File {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.stream.as_ref().map_or(Ok(0), |mut stream| stream.read(out))
    }
}

impl Waits for File {
    fn wait(&self, waker: &Waker) {
        if let Some(stream) = &self.stream {
            stream.wait(waker);
        }
    }
}

impl Read for File {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = (&self.bytes[self.at..]).read(out)?;
        self.at += n;
        Ok(n)
    }
}

impl Write for File {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(stream) = &mut self.stream {
            return stream.write(bytes);
        }
        self.bytes.extend_from_slice(bytes);
        self.dirty = true;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        if ::std::mem::take(&mut self.dirty) { write(&self.path, &self.bytes) } else { Ok(()) }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[derive(Default)]
pub struct OpenOptions {
    append: bool,
}

impl OpenOptions {
    pub fn new() -> OpenOptions {
        OpenOptions::default()
    }
    pub fn read(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn write(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn create(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn truncate(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn append(&mut self, append: bool) -> &mut Self {
        self.append = append;
        self
    }
    pub fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
        if self.append { File::open(&path).or_else(|_| File::create(path)) } else { File::create(path) }
    }
}

/// tempfile's file beside another, which becomes it.
pub struct NamedTempFile(Vec<u8>, File);

#[derive(Debug)]
pub struct PersistError {
    pub error: io::Error,
}

impl From<PersistError> for io::Error {
    fn from(e: PersistError) -> io::Error {
        e.error
    }
}

impl NamedTempFile {
    pub fn new_in(folder: impl AsRef<Path>) -> io::Result<NamedTempFile> {
        Ok(NamedTempFile(Vec::new(), File::at(folder.as_ref().join(".new"))))
    }
    pub fn as_file(&self) -> &File {
        &self.1
    }
    pub fn path(&self) -> &Path {
        &self.1.path
    }
    pub fn persist(self, path: impl AsRef<Path>) -> Result<(), PersistError> {
        write(path, self.0).map_err(|error| PersistError { error })
    }
    pub fn persist_noclobber(self, path: impl AsRef<Path>) -> Result<(), PersistError> {
        if node(path.as_ref()).is_ok() {
            return Err(PersistError { error: io::ErrorKind::AlreadyExists.into() });
        }
        self.persist(path)
    }
}

impl Write for NamedTempFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
