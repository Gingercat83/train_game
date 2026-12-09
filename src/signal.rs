use std::cmp::Ordering::Equal;

use anyhow::{Result, bail};
use rand::random_bool;

use crate::{
    TICKS_PER_SECOND,
    control_point::{ControlPoint, Signal, SignalColor, SignalState, SpeedControl, SpeedSign},
    render::{DynamicRender, FlashingRender, METERS_PER_CHAR},
};

pub const MAX_SPEED_LIMIT: u16 = 160;
pub const MIN_SPEED_LIMIT: u16 = 40;
pub const MIN_LINE_SPEED: u16 = 80;
pub const MAX_JUNCTION_SPEED: u16 = 120;

pub const CONTROL_POINT_RANGE: f64 = 250.0;
pub const DECELERATION: f64 = 13600.0;

pub fn calc_start_speed(end_speed: f64, distance_meters: f64, deceleration: f64) -> f64 {
    // v^2 = v0^2 + 2a*x
    // v0^2 = v^2 - 2a*x
    let distance_km = distance_meters / 1000.0;
    let accel = -f64::abs(deceleration);
    let start_speed = f64::sqrt(f64::powi(end_speed, 2) - (2.0 * distance_km * accel));
    start_speed
}

pub fn calc_stopping_distance(end_speed: f64, start_speed: f64, deceleration: f64) -> f64 {
    // v^2 = v0^2 + 2a*x
    // v^2 - v0^2 = 2a*x
    // x = (v^2 - v0^2) / 2a
    let accel = -f64::abs(deceleration);
    let distance_km = (f64::powi(end_speed, 2) - f64::powi(start_speed, 2)) / (2.0 * accel);
    let distance_meters = distance_km * 1000.0;
    distance_meters
}

#[derive(Debug)]
pub struct Signals {
    signals: Vec<Signal>,
    speed_signs: Vec<SpeedSign>,
}

impl FlashingRender for Signals {
    fn render(&self, position_meters: f64, tick: u64) -> Result<()> {
        for signal in &self.signals {
            signal.render(position_meters, tick)?;
        }
        for sign in &self.speed_signs {
            sign.render(position_meters)?;
        }
        Ok(())
    }
}

impl Signals {
    pub fn new() -> Self {
        Signals {
            signals: Vec::new(),
            speed_signs: Vec::new(),
        }
    }

    pub fn add_signal(&mut self, sig: Signal) {
        self.signals.push(sig);

        // sort signals array by position in descending order
        // signals further down the track (greater position) should appear
        // first in the array
        self.signals.sort_by(|s0, s1| {
            s1.position_meters()
                .partial_cmp(&s0.position_meters())
                .unwrap_or(Equal)
        });
    }

    /// Index 0 is the signal furthest down the track.
    pub fn get_signal(&self, index: usize) -> Option<&Signal> {
        self.signals.get(index)
    }

    /// Index 0 is the signal furthest down the track.
    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }

    pub fn set_signal_stop(&mut self, index: usize) -> Result<()> {
        let Some(sig) = self.signals.get_mut(index) else {
            bail!("Signal #{index} does not exist")
        };

        sig.state.color = SignalColor::Red;
        sig.state.is_flashing = false;

        self.update_signals();

        Ok(())
    }

    pub fn set_signal_clear(&mut self, index: usize) -> Result<()> {
        if index == 0 {
            bail!("The last signal must remain at stop")
        }

        let Some(sig) = self.signals.get_mut(index) else {
            bail!("Signal #{index} does not exist")
        };

        sig.state.color = SignalColor::Green;

        self.update_signals();

        Ok(())
    }

    /// Sets this signal to clear and the next signal to stop,
    /// simulating the train ahead traveling down the line.
    pub fn set_stop_next(&mut self, index: usize) -> Result<()> {
        if index == 0 {
            bail!("The last signal must remain at stop")
        }
        let Some(this_sig) = self.signals.get_mut(index) else {
            bail!("Signal #{index} does not exist")
        };

        this_sig.state.color = SignalColor::Green;

        let next_sig = self
            .signals
            .get_mut(index - 1)
            .expect("just checked that index is not zero");

        next_sig.state.color = SignalColor::Red;
        next_sig.state.is_flashing = false;

        self.update_signals();

        Ok(())
    }

    pub fn set_signal_speed_limit(&mut self, index: usize, speed_limit: Option<u16>) -> Result<()> {
        let Some(sig) = self.signals.get_mut(index) else {
            bail!("Signal #{index} does not exist")
        };

        sig.speed_limit = speed_limit;

        self.update_signals();

        Ok(())
    }

    pub fn clear_all_signals(&mut self) {
        for (i, signal) in self.signals.iter_mut().enumerate() {
            // we sill want the last signal to be red
            if i == 0 {
                signal.state.color = SignalColor::Red;
                signal.state.is_flashing = false;
            } else {
                signal.state.color = SignalColor::Green;
            }
        }

        self.update_signals();
    }

    pub fn update_signals(&mut self) {
        const YELLOW_SIGNAL_THRESHOLD: u16 = 60;

        if self.signals.len() <= 1 {
            return;
        }

        // create a working copy to update
        let mut signals_copy = self.signals.clone();

        for i in 1..signals_copy.len() {
            // only update if this signal is clear
            // if a signal is red, updating is skipped
            if !signals_copy[i].is_clear() {
                continue;
            }

            // get the signals
            let next_signal = signals_copy[i - 1].clone();
            let this_signal = &mut signals_copy[i];

            // distance between signals
            let dist = next_signal.position_meters() - this_signal.position_meters();

            // line speed at this signal
            let line_speed = self.get_line_speed(this_signal.position_meters());
            // line speed at next signal
            let next_line_speed = self.get_line_speed(next_signal.position_meters());

            let next_signal_speed = next_signal.speed_control();

            // get speed limit at next signal
            let next_speed_limit = next_signal_speed
                .limit
                .unwrap_or(next_line_speed)
                .min(next_signal.speed_limit.unwrap_or(next_line_speed));

            // there may not be a speed reduction
            // the signal should not show a reduction if the reduction
            // would be higher than line speed
            let reduction_maybe = if next_speed_limit < next_line_speed {
                Some(next_speed_limit)
            } else {
                None
            };

            // absolute max speed at this signal
            // the displayed speed limit may be lower than this
            let this_speed_limit = this_signal.speed_limit.unwrap_or(line_speed);

            // find the max speed for this signal
            // if the next signal has a reduced speed limit, calculate the max speed
            // if there is no reduced speed limit at the next signal, do not reduce max speed
            // signals should not show line speed information
            let max_speed = if next_speed_limit < next_line_speed {
                let speed = calc_start_speed(next_speed_limit as f64, dist, DECELERATION);
                let speed_rounded = ((speed / 10.0).round() as u16) * 10;
                speed_rounded
            } else {
                line_speed
            };

            // the max speed cannot be faster than current signal's speed limit
            let max_speed = max_speed.min(this_speed_limit);

            // check max speed against line speed
            // the signal should not display a limit higher than line speed
            let max_speed_maybe = if max_speed < line_speed {
                Some(max_speed)
            } else {
                None
            };

            // next signal is red
            // this signal should be solid yellow and optionally displaying speed limit
            if !next_signal.is_clear() || next_speed_limit == 0 {
                this_signal.state = SignalState {
                    color: SignalColor::Yellow,
                    is_flashing: false,
                    speed: SpeedControl {
                        limit: max_speed_maybe,
                        reduction: Some(0),
                    },
                }
            }
            // next signal is solid yellow or its speed limit is below threshold
            // this signal should be flashing yellow and optionally display a reduction
            else if (next_signal.state.color == SignalColor::Yellow
                && !next_signal.state.is_flashing)
                || (next_speed_limit < this_speed_limit
                    && next_speed_limit < next_line_speed
                    && next_speed_limit <= YELLOW_SIGNAL_THRESHOLD)
            {
                this_signal.state = SignalState {
                    color: SignalColor::Yellow,
                    is_flashing: true,
                    speed: SpeedControl {
                        limit: max_speed_maybe,
                        reduction: reduction_maybe,
                    },
                }
            }
            // next signal has a reduced speed limit
            // this signal should be flashing green and show the reduction
            else if reduction_maybe.is_some() {
                this_signal.state = SignalState {
                    color: SignalColor::Green,
                    is_flashing: true,
                    speed: SpeedControl {
                        limit: max_speed_maybe,
                        reduction: reduction_maybe,
                    },
                }
            }
            // no reduction at next signal
            // this signal should be solid green and optionally display speed limit
            else {
                this_signal.state = SignalState {
                    color: SignalColor::Green,
                    is_flashing: false,
                    speed: SpeedControl {
                        limit: max_speed_maybe,
                        reduction: None,
                    },
                }
            }
        }

        // merge copy back into original
        self.signals = signals_copy;
    }

    pub fn set_random_stop_signals(&mut self) {
        const RED_CHANCE: f64 = 0.1;
        for i in 0..self.signals.len() {
            if random_bool(RED_CHANCE) {
                self.set_signal_stop(i).unwrap();
            }
        }

        self.update_signals();
    }

    pub fn update_stop_signals(&mut self, train_position: f64, tick_counter: u64) {
        const DISTANCE_THRESHOLD: f64 = 750.0;
        const SIGNAL_CLEAR_CHANCE_PER_SEC: f64 = 0.075;

        // only run this function every second
        let run_every = TICKS_PER_SECOND;
        if tick_counter % run_every != 0 {
            return;
        }

        // get first red signal in front of the train
        let mut red_signal_index: usize = 0;

        // loop in reverse because farther signals appear
        // first in the list of signals
        // exclude 0 because it is the last signal, which should stay red
        for i in (1..self.signals.len()).rev() {
            let signal = &self.signals[i];
            // signal is in front of the train and is red
            if signal.position_meters() > train_position && !signal.is_clear() {
                red_signal_index = i;
                break;
            }
        }

        // exit if a red signal was not found
        if red_signal_index == 0 {
            return;
        };

        let red_signal = &self.signals[red_signal_index];
        let distance = red_signal.position_meters() - train_position;

        // if the train is too far away, do not continue to clear the signal
        if distance > DISTANCE_THRESHOLD {
            return;
        }

        let should_clear_signal = random_bool(SIGNAL_CLEAR_CHANCE_PER_SEC);
        if should_clear_signal {
            // either clear the signal or propogate red state to next signal
            if random_bool(0.5) {
                self.set_signal_clear(red_signal_index).unwrap();
            } else {
                self.set_stop_next(red_signal_index).unwrap();
            }
        }

        self.update_signals();
    }

    pub fn get_line_speed(&self, position_meters: f64) -> u16 {
        let mut line_speed = MAX_SPEED_LIMIT;

        for sign in &self.speed_signs {
            // get the sign's speed limit and position
            // if the sign is not a speed limit sign, go to the next one
            let Some(limit) = sign.speed_control().limit else {
                continue;
            };
            let sign_pos = sign.position_meters();

            // the line speed is the most recently passed speed limit sign
            if sign_pos < position_meters {
                line_speed = limit;
                break;
            }
        }

        line_speed
    }

    pub fn add_sign(&mut self, sign: SpeedSign) {
        self.speed_signs.push(sign);

        // sort signs array by position in descending order
        // signs further down the track (greater position) should appear
        // first in the array
        self.speed_signs.sort_by(|s0, s1| {
            s1.position_meters()
                .partial_cmp(&s0.position_meters())
                .unwrap_or(Equal)
        });
    }

    pub fn get_sign(&self, index: usize) -> Option<&SpeedSign> {
        self.speed_signs.get(index)
    }

    pub fn signs(&self) -> &[SpeedSign] {
        &self.speed_signs
    }

    pub fn nudge_signs(&mut self) {
        const MIN_SEPERATION: f64 = METERS_PER_CHAR * 6.0;

        // create working copy of signs array
        let mut signs_copy = self.speed_signs.clone();

        for sign in &mut signs_copy {
            // check against each sign or signal position
            for signal in &self.signals {
                let seperation = sign.position_meters() - signal.position_meters();

                // check if sign is too close to signal
                if seperation.abs() < MIN_SEPERATION {
                    let direction = seperation.signum();

                    // nudge sign
                    let new_pos = sign.position_meters() + MIN_SEPERATION * direction;
                    sign.set_position(new_pos);
                }
            }
        }

        // merge copy back into original
        self.speed_signs = signs_copy;
    }

    pub fn control_points(&self) -> impl Iterator<Item = &dyn ControlPoint> {
        let signals_iter = self.signals.iter().map(|s| s as &dyn ControlPoint);
        let signs_iter = self.speed_signs.iter().map(|s| s as &dyn ControlPoint);
        signals_iter.chain(signs_iter)
    }

    pub fn cleanup(&mut self, train_position: f64) {
        let new_signals: Vec<Signal> = self
            .signals
            .iter()
            .cloned()
            // only keep the signals in front of the train
            .filter(|s| s.position_meters() >= train_position)
            .collect();
        self.signals = new_signals;

        let new_signs: Vec<SpeedSign> = self
            .speed_signs
            .iter()
            .cloned()
            // only keep the signals in front of the train
            .filter(|s| s.position_meters() >= train_position)
            .collect();
        self.speed_signs = new_signs
    }

    pub fn wipe(&mut self) {
        self.signals = Vec::new();
        self.speed_signs = Vec::new();
    }
}
