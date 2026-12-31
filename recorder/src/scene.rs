/// What is where: the screen, the part of it in the video, and the places the shell is at. All go by the screen's own
/// corner and size, as the shell measures them.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Scene {
    pub screen: String,
    pub size: (i32, i32),
    pub video: Rect,
    /// The picture there is stays: what hides the shell from it is off for a moment.
    pub hold: bool,
    pub places: Vec<Rect>,
}

/// Left, top, width and height.
pub type Rect = [i32; 4];

impl Scene {
    /// `SCREEN WIDTHxHEIGHT VIDEO go|hold PLACE...`, where a rectangle is `X,Y,W,H`.
    pub fn read(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        let screen = words.next()?.to_string();
        let (width, height) = words.next()?.split_once('x')?;
        let size = (width.parse().ok().filter(|w| *w > 0)?, height.parse().ok().filter(|h| *h > 0)?);
        let video = rect(words.next()?).filter(|v| v[2] > 0 && v[3] > 0)?;
        let hold = words.next()? == "hold";
        Some(Self { screen, size, video, hold, places: words.map(rect).collect::<Option<_>>()? })
    }

    /// The part of a place that is in the video: as left, top, right and bottom in a picture of the screen, and in the video.
    pub fn part(&self, place: Rect, picture: (u32, u32), frame: (u32, u32)) -> Option<([i32; 4], [i32; 4])> {
        let [vx, vy, vw, vh] = self.video;
        let (left, top) = (place[0].max(vx).max(0), place[1].max(vy).max(0));
        let (right, bottom) = ((place[0] + place[2]).min(vx + vw).min(self.size.0), (place[1] + place[3]).min(vy + vh).min(self.size.1));
        let scaled = |[l, t, r, b]: [i32; 4], of: (i32, i32), to: (u32, u32)| {
            let along = |at: i32, of: i32, pixels: u32| (f64::from(at) * f64::from(pixels) / f64::from(of)).round() as i32;
            [along(l, of.0, to.0), along(t, of.1, to.1), along(r, of.0, to.0), along(b, of.1, to.1)]
        };
        (left < right && top < bottom).then(|| {
            let within = [left - vx, top - vy, right - vx, bottom - vy];
            (scaled([left, top, right, bottom], self.size, picture), scaled(within, (vw, vh), frame))
        })
    }
}

fn rect(word: &str) -> Option<Rect> {
    word.split(',').map(|n| n.parse().ok()).collect::<Option<Vec<i32>>>()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_found_in_a_video_of_part_of_a_scaled_screen() {
        let scene = Scene::read("DP-2 1280x720 100,100,400,200 go 0,0,200,150 600,600,50,50\n").unwrap();
        let of = |i: usize| scene.part(scene.places[i], (2560, 1440), (800, 400));
        assert_eq!(of(0), Some(([200, 200, 400, 300], [0, 0, 200, 100])));
        assert_eq!(of(1), None);
    }

    #[test]
    fn a_line_that_is_not_whole_is_none() {
        assert_eq!(Scene::read("DP-2 1280x720 0,0,1280,720"), None);
        assert_eq!(Scene::read("DP-2 1280x720 0,0,1280,720 go 1,2,3"), None);
        assert!(Scene::read("DP-2 1280x720 0,0,1280,720 hold").is_some_and(|s| s.hold && s.places.is_empty()));
    }
}
