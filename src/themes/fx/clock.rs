//! common/EffectClock.qml: the time every effect moves by, in doubles as QML's `real`.

/// Steps like EffectClock: each step's real time is capped at 0.1 s and scaled by
/// `time_scale` into `dt`; `clock` sums it, and `sim_time` follows in fixed steps of
/// 1 / `frame_rate` (or every step, at a `frame_rate` of 0).
#[derive(Clone, Copy, Debug)]
pub struct EffectClock {
    pub clock: f64,
    pub sim_time: f64,
    acc: f64,
    /// Ticks a second the effect means to run at; 0 is every displayed frame.
    pub frame_rate: u32,
    /// The user's speed for this kind of effect (`[Appearance] *Speed`).
    pub time_scale: f32,
}

impl Default for EffectClock {
    fn default() -> Self {
        EffectClock::new(60, 1.0)
    }
}

impl EffectClock {
    pub fn new(frame_rate: u32, time_scale: f32) -> EffectClock {
        EffectClock { clock: 0.0, sim_time: 0.0, acc: 0.0, frame_rate, time_scale }
    }

    pub fn step(&self) -> f64 {
        1.0 / self.frame_rate.max(1) as f64
    }

    /// Advances by `real_dt` seconds; returns the effect's `dt`, or 0 when it did not
    /// tick (EffectClock emits nothing then).
    pub fn advance(&mut self, real_dt: f64) -> f64 {
        let dt = real_dt.min(0.1) * self.time_scale.max(0.0) as f64;
        if dt <= 0.0 {
            return 0.0;
        }
        self.clock += dt;
        if self.frame_rate == 0 {
            self.sim_time += dt;
            return dt;
        }
        let step = self.step();
        self.acc += dt;
        if self.acc > 8.0 / 60.0 {
            self.acc = step;
        }
        while self.acc >= step / 2.0 {
            self.acc -= step;
            self.sim_time += step;
        }
        dt
    }
}
