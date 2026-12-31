//! The brightness of external monitors, over DDC/CI: the pair of wires in the display's cable
//! that a monitor takes commands on, which the kernel gives as /dev/i2c-*. The package's udev
//! rule opens those of the graphics cards to whoever sits at the computer. Everything here
//! waits on the monitor, so it is for a thread.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::Mutex,
    thread::sleep,
    time::Duration,
};

/// What answers on the wires: the monitor's description of itself, and its controls.
const EDID: libc::c_ulong = 0x50;
const CONTROLS: libc::c_ulong = 0x37;
/// The ioctl that says which of them a file talks to.
const I2C_SLAVE: libc::c_ulong = 0x0703;
/// The control's number in the standard.
const BRIGHTNESS: u8 = 0x10;
/// What a monitor may take before it answers, and before it hears the next command.
const PAUSE: Duration = Duration::from_millis(50);

/// One conversation at a time, as an answer goes to whoever reads first.
static TALKING: Mutex<()> = Mutex::new(());

/// Where a monitor takes its commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wire(PathBuf);

fn open(path: &Path, address: libc::c_ulong) -> io::Result<File> {
    let file = File::options().read(true).write(true).open(path)?;
    if unsafe { libc::ioctl(file.as_raw_fd(), I2C_SLAVE as _, address) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

fn sum(start: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(start, |sum, b| sum ^ b)
}

fn message(body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x51, 0x80 | body.len() as u8];
    out.extend(body);
    out.push(sum(0x6e, &out));
    out
}

/// The brightness and its maximum in a monitor's answer.
fn parse(answer: &[u8; 11]) -> Option<(u32, u32)> {
    let [0x6e, 0x88, 0x02, 0, BRIGHTNESS, _, max_high, max_low, high, low, check] = *answer else { return None };
    let max = u32::from(u16::from_be_bytes([max_high, max_low]));
    (check == sum(0x50, &answer[..10]) && max > 0).then(|| (u32::from(u16::from_be_bytes([high, low])).min(max), max))
}

impl Wire {
    /// The brightness and its maximum. Monitors miss a question now and then.
    pub fn read(&self) -> io::Result<(u32, u32)> {
        let _talking = TALKING.lock();
        let mut file = open(&self.0, CONTROLS)?;
        let mut ask = || {
            file.write_all(&message(&[0x01, BRIGHTNESS]))?;
            sleep(PAUSE);
            let mut answer = [0; 11];
            file.read_exact(&mut answer)?;
            parse(&answer).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
        };
        ask().or_else(|_| {
            sleep(PAUSE);
            ask()
        })
    }

    pub fn write(&self, value: u32) -> io::Result<()> {
        let _talking = TALKING.lock();
        let [high, low] = (value as u16).to_be_bytes();
        open(&self.0, CONTROLS)?.write_all(&message(&[0x03, BRIGHTNESS, high, low]))?;
        sleep(PAUSE);
        Ok(())
    }
}

/// The names in a folder that start so, by their number.
fn numbered(dir: impl AsRef<Path>, start: &str) -> Vec<String> {
    let number = |name: &String| name.trim_start_matches(|c: char| !c.is_ascii_digit()).split('-').next().and_then(|n| n.parse::<u32>().ok());
    let mut names: Vec<String> =
        fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.starts_with(start)).collect();
    names.sort_by_key(|name| (number(name), name.clone()));
    names
}

/// The wires to the monitor on an output, by what the driver says or else by which wires give the
/// description the kernel has of that monitor (NVIDIA's driver says nothing).
fn wires(output: &str) -> Option<Wire> {
    let drm = Path::new("/sys/class/drm");
    let edid = |connector: &str| fs::read(drm.join(connector).join("edid")).ok().filter(|edid| edid.len() >= 128);
    let connected: Vec<(String, Vec<u8>)> = numbered(drm, "card").into_iter().filter_map(|c| Some((edid(&c)?, c))).map(|(e, c)| (c, e)).collect();
    let (connector, wanted) = connected.iter().find(|(c, _)| c.split_once('-').is_some_and(|(_, name)| name == output))?;
    let dir = drm.join(connector);
    let told = numbered(&dir, "i2c-").into_iter().next().or_else(|| fs::canonicalize(dir.join("ddc")).ok()?.file_name()?.to_str().map(String::from));
    if let Some(bus) = told.filter(|name| name.starts_with("i2c-")) {
        return Some(Wire(Path::new("/dev").join(bus)));
    }
    // Two alike that don't tell their serial numbers: in the order of their connectors.
    let before = connected.iter().take_while(|(c, _)| c != connector).filter(|(_, e)| e[..128] == wanted[..128]).count();
    let describes = |bus: &String| {
        let mut found = [0; 128];
        let read = open(&Path::new("/dev").join(bus), EDID).and_then(|mut f| f.write_all(&[0]).and_then(|()| f.read_exact(&mut found)));
        read.is_ok() && found == wanted[..128]
    };
    let _talking = TALKING.lock();
    let bus = numbered("/dev", "i2c-").into_iter().filter(|bus| of_a_card(bus)).filter(describes).nth(before)?;
    Some(Wire(Path::new("/dev").join(bus)))
}

/// Whether the wires are a graphics card's: others lead to the memory's and the mainboard's chips.
fn of_a_card(bus: &str) -> bool {
    let device = fs::canonicalize(Path::new("/sys/class/i2c-dev").join(bus).join("device"));
    device.is_ok_and(|d| d.ancestors().any(|d| fs::read_to_string(d.join("class")).is_ok_and(|class| class.starts_with("0x03"))))
}

/// The monitor on an output with its brightness and the maximum, if it answers.
pub fn find(output: &str) -> Option<(Wire, u32, u32)> {
    let wire = wires(output)?;
    let (value, max) = wire.read().ok()?;
    Some((wire, value, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_as_the_standard_has_it() {
        assert_eq!(message(&[0x01, BRIGHTNESS]), [0x51, 0x82, 0x01, 0x10, 0xac]);
        assert_eq!(message(&[0x03, BRIGHTNESS, 0, 50]), [0x51, 0x84, 0x03, 0x10, 0x00, 0x32, 0x9a]);
        let mut answer = [0x6e, 0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x32, 0];
        answer[10] = sum(0x50, &answer[..10]);
        assert_eq!((answer[10], parse(&answer)), (0xf2, Some((50, 100))));
        assert_eq!(parse(&[0x6e, 0x80, 0xbe, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
