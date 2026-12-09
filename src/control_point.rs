use anyhow::Result;
use color_print::cformat;

use crate::{
    TICKS_PER_SECOND,
    render::{DynamicRender, Element, Entity, FlashingRender, Position, TRACK_Y},
    signal::{DECELERATION, calc_stopping_distance},
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SpeedControl {
    pub limit: Option<u16>,
    pub reduction: Option<u16>,
    // pub is_permanent: bool,
}

pub trait ControlPoint {
    fn speed_control(&self) -> SpeedControl;
    fn position_meters(&self) -> f64;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpeedSignType {
    Limit(u16),
    Reduction(u16),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedSign {
    speed_type: SpeedSignType,
    position_meters: f64,
}

impl DynamicRender for SpeedSign {
    fn render(&self, position_meters: f64) -> Result<()> {
        let sign_text = match self.speed_type {
            SpeedSignType::Limit(lim) => cformat!("<c,bold>[{lim:3}]</>"),
            SpeedSignType::Reduction(red) => cformat!("<y>[<i>{red:3}</>]</>"),
        };

        Entity {
            position_meters: self.position_meters,
            element: Element {
                lines: vec![cformat!("{sign_text}"), cformat!("  <black!>|</>")],
                position: Position {
                    x: 0,
                    y: TRACK_Y - 2,
                },
            },
        }
        .render(position_meters)?;

        Ok(())
    }
}

impl ControlPoint for SpeedSign {
    fn speed_control(&self) -> SpeedControl {
        match self.speed_type {
            SpeedSignType::Limit(lim) => SpeedControl {
                limit: Some(lim),
                reduction: None,
            },
            SpeedSignType::Reduction(red) => SpeedControl {
                limit: None,
                reduction: Some(red),
            },
        }
    }

    fn position_meters(&self) -> f64 {
        self.position_meters
    }
}

impl SpeedSign {
    pub fn new(speed_type: SpeedSignType, position_meters: f64) -> Self {
        Self {
            speed_type,
            position_meters,
        }
    }

    pub fn reduction_sign(&self, start_speed: u16) -> Option<SpeedSign> {
        let speed_limit = self.speed_control().limit?;

        let dist = calc_stopping_distance(speed_limit as f64, start_speed as f64, DECELERATION);

        let reduction = SpeedSign {
            speed_type: SpeedSignType::Reduction(speed_limit),
            position_meters: self.position_meters - dist,
        };

        Some(reduction)
    }

    pub fn set_position(&mut self, position_meters: f64) {
        self.position_meters = position_meters;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]

pub enum SignalColor {
    #[default]
    Red,
    Yellow,
    Green,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SignalState {
    pub color: SignalColor,
    pub is_flashing: bool,
    pub speed: SpeedControl,
}

impl SignalState {
    fn is_red(&self) -> bool {
        self.color == SignalColor::Red && !self.is_flashing
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub state: SignalState,
    pub speed_limit: Option<u16>,
    position_meters: f64,
}

impl ControlPoint for Signal {
    fn speed_control(&self) -> SpeedControl {
        // solid red signal: stop (speed limit 0)
        if self.state.color == SignalColor::Red && !self.state.is_flashing {
            SpeedControl {
                limit: Some(0),
                reduction: None,
            }
        }
        // solid yellow signal: stop ahead (speed reduction 0)
        else if self.state.color == SignalColor::Yellow && !self.state.is_flashing {
            SpeedControl {
                reduction: Some(0),
                ..self.state.speed
            }
        } else {
            self.state.speed
        }
    }

    fn position_meters(&self) -> f64 {
        self.position_meters
    }
}

impl FlashingRender for Signal {
    fn render(&self, position_meters: f64, tick: u64) -> Result<()> {
        let flashing_interval = (tick * 2 / TICKS_PER_SECOND) % 2 == 0;
        // flashing signal turns off
        let signal_light = if self.state.is_flashing && flashing_interval {
            match self.state.color {
                SignalColor::Red => cformat!("<black!>x</>"),
                SignalColor::Yellow => cformat!("<black!>o</>"),
                SignalColor::Green => cformat!("<black!>*</>"),
            }
        }
        // solid signal or flashing turns on
        else {
            match self.state.color {
                SignalColor::Red => cformat!("<r!,bold>x</>"),
                SignalColor::Yellow => cformat!("<y!,bold>o</>"),
                SignalColor::Green => cformat!("<g!,bold>*</>"),
            }
        };

        // render signal light portion
        Entity {
            position_meters: self.position_meters,
            element: Element {
                lines: vec![
                    cformat!("<black!> _</>"),
                    cformat!("<black!>|</>{}<black!>|</>", signal_light),
                    cformat!("<black!>|_|</>"),
                    cformat!(""),
                    cformat!("<black!> |</>"),
                ],
                position: Position {
                    x: 1,
                    y: TRACK_Y - 5,
                },
            },
        }
        .render(position_meters)?;

        // number to display
        let display_num;
        // whether to display a speed limit or reduction
        let display_reduction;

        // stop signal: display nothing
        if self.state.color == SignalColor::Red && !self.state.is_flashing {
            display_num = None;
            display_reduction = false;
        }
        // solid yellow signal: show speed limit if it exists
        else if self.state.color == SignalColor::Yellow && !self.state.is_flashing {
            // only display a speed limit if the signal has a permanent speed limit
            // if the signal would otherwise show line speed, do not show speed limit
            display_num = if self.speed_limit.is_some() {
                self.state.speed.limit
            } else {
                None
            };
            display_reduction = false;
        }
        // proceed signal
        else {
            let SpeedControl { limit, reduction } = self.state.speed;
            match (limit, reduction) {
                (None, None) => {
                    display_num = None;
                    display_reduction = false;
                }
                (Some(lim), None) => {
                    display_num = Some(lim);
                    display_reduction = false;
                }
                (None, Some(red)) => {
                    display_num = Some(red);
                    display_reduction = true;
                }
                (Some(lim), Some(red)) => {
                    display_num = Some(lim.min(red));
                    display_reduction = red < lim;
                }
            }
        }

        let speed_display = if let Some(num) = display_num {
            if display_reduction {
                cformat!("<y!,i>{num:3}</>")
            } else {
                cformat!("<w!,bold>{num:3}</>")
            }
        } else {
            cformat!("<black!>___</>")
        };

        // let speed_display = match self.state {
        //     S::Red => cformat!("<black>___</>"),
        //     S::Yellow(speed) | S::Green(speed) => {
        //         let SpeedControl {
        //             limit, reduction, ..
        //         } = speed;
        //         match (limit, reduction) {
        //             (None, None) | (None, Some(0)) => cformat!("<black!>___</>"),
        //             (_, Some(0)) if self.speed_limit.is_none() => cformat!("<black!>___</>"),
        //             (Some(limit), None) => cformat!("<w!,bold>{limit:3}</>"),
        //             (None, Some(red)) => cformat!("<y!,i>{red:3}</>"),
        //             (Some(limit), Some(red)) if (limit <= red || red == 0) => {
        //                 cformat!("<w!,bold>{limit:3}</>")
        //             }
        //             (Some(_), Some(red)) => cformat!("<y!,i>{red:3}</>"),
        //         }
        //     }
        // };

        Entity {
            position_meters: self.position_meters,
            element: Element {
                lines: vec![
                    cformat!("<black!>[</>{}<black!>]</>", speed_display),
                    cformat!("<black!>  |</>"),
                ],
                position: Position {
                    x: 0,
                    y: TRACK_Y - 2,
                },
            },
        }
        .render(position_meters)?;

        Ok(())
    }
}

impl Signal {
    pub fn new(position_meters: f64) -> Self {
        Signal {
            state: SignalState::default(),
            speed_limit: None,
            position_meters,
        }
    }

    pub fn is_clear(&self) -> bool {
        !self.state.is_red()
    }
}
