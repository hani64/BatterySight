use crate::model::Charge;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoltageCurve {
    SolaarLiIon,

    HeadsetControlG633,

    HeadsetControlG533,

    HeadsetControlG535,

    HeadsetControlGPro,

    ProXWirelessGhub,
}

const SOLAAR_LIION: &[(u16, u8)] = &[
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3811, 50),
    (3778, 40),
    (3751, 30),
    (3717, 20),
    (3671, 10),
    (3646, 5),
    (3579, 2),
    (3500, 0),
];

const HEADSETCONTROL_G633: &[(u16, u8)] = &[
    (4100, 100),
    (3950, 80),
    (3850, 60),
    (3750, 40),
    (3650, 20),
    (3500, 10),
    (3300, 5),
    (3150, 0),
];

const HEADSETCONTROL_G533: &[(u16, u8)] = &[
    (4200, 100),
    (3850, 50),
    (3790, 30),
    (3750, 20),
    (3680, 5),
    (3330, 0),
];

const HEADSETCONTROL_G535: &[(u16, u8)] = &[
    (4175, 100),
    (3817, 50),
    (3766, 30),
    (3730, 20),
    (3664, 5),
    (3310, 0),
];

const HEADSETCONTROL_GPRO: &[(u16, u8)] = &[
    (4150, 100),
    (3830, 50),
    (3780, 30),
    (3740, 20),
    (3670, 5),
    (3320, 0),
];

const PRO_X_WIRELESS_GHUB: &[(u16, u8)] = &[
    (4102, 100),
    (4046, 95),
    (3993, 90),
    (3950, 85),
    (3915, 80),
    (3877, 75),
    (3838, 70),
    (3809, 65),
    (3789, 60),
    (3772, 55),
    (3758, 50),
    (3747, 45),
    (3736, 40),
    (3722, 35),
    (3707, 30),
    (3687, 25),
    (3661, 20),
    (3644, 15),
    (3548, 10),
    (3426, 5),
    (3293, 0),
];

struct ChargingCurve {
    ascending: &'static [(u16, u16)],

    descending: &'static [(u16, u16)],

    peak_region_mv: u16,
    topping_fall_mv: u16,
}

const PRO_X_WIRELESS_GHUB_CHARGING: ChargingCurve = ChargingCurve {
    ascending: PRO_X_WIRELESS_GHUB_ASCENDING,
    descending: PRO_X_WIRELESS_GHUB_DESCENDING,
    peak_region_mv: 4255,
    topping_fall_mv: 10,
};

const PRO_X_WIRELESS_GHUB_ASCENDING: &[(u16, u16)] = &[
    (3444, 18),
    (3532, 45),
    (3590, 71),
    (3635, 98),
    (3670, 126),
    (3700, 153),
    (3726, 181),
    (3749, 209),
    (3770, 237),
    (3789, 265),
    (3806, 294),
    (3822, 322),
    (3836, 351),
    (3850, 380),
    (3862, 409),
    (3874, 438),
    (3885, 467),
    (3895, 496),
    (3903, 525),
    (3910, 554),
    (3915, 584),
    (3918, 613),
    (3921, 642),
    (3923, 672),
    (3925, 701),
    (3926, 730),
    (3928, 760),
    (3929, 789),
    (3931, 819),
    (3932, 848),
    (3934, 878),
    (3935, 907),
    (3937, 937),
    (3939, 966),
    (3940, 996),
    (3942, 1025),
    (3944, 1055),
    (3946, 1084),
    (3948, 1114),
    (3949, 1144),
    (3951, 1173),
    (3953, 1203),
    (3955, 1233),
    (3957, 1262),
    (3959, 1292),
    (3961, 1322),
    (3963, 1351),
    (3965, 1381),
    (3967, 1411),
    (3969, 1441),
    (3971, 1470),
    (3973, 1500),
    (3975, 1530),
    (3976, 1560),
    (3978, 1590),
    (3980, 1619),
    (3982, 1649),
    (3983, 1679),
    (3985, 1709),
    (3987, 1739),
    (3989, 1769),
    (3990, 1799),
    (3992, 1829),
    (3993, 1859),
    (3995, 1889),
    (3996, 1919),
    (3998, 1948),
    (4000, 1978),
    (4001, 2008),
    (4002, 2038),
    (4004, 2068),
    (4005, 2099),
    (4006, 2129),
    (4008, 2159),
    (4009, 2189),
    (4010, 2219),
    (4011, 2249),
    (4012, 2279),
    (4013, 2309),
    (4014, 2339),
    (4015, 2369),
    (4016, 2399),
    (4017, 2429),
    (4017, 2460),
    (4018, 2490),
    (4019, 2520),
    (4020, 2550),
    (4020, 2580),
    (4021, 2610),
    (4022, 2640),
    (4022, 2671),
    (4023, 2701),
    (4024, 2731),
    (4024, 2761),
    (4025, 2791),
    (4025, 2821),
    (4026, 2852),
    (4027, 2882),
    (4027, 2912),
    (4028, 2942),
    (4028, 2972),
    (4029, 3003),
    (4029, 3033),
    (4030, 3063),
    (4030, 3093),
    (4031, 3123),
    (4031, 3154),
    (4032, 3184),
    (4033, 3214),
    (4033, 3244),
    (4034, 3275),
    (4034, 3305),
    (4035, 3335),
    (4035, 3365),
    (4036, 3396),
    (4037, 3426),
    (4037, 3456),
    (4038, 3487),
    (4038, 3517),
    (4039, 3547),
    (4039, 3577),
    (4040, 3608),
    (4041, 3638),
    (4041, 3668),
    (4042, 3699),
    (4043, 3729),
    (4043, 3759),
    (4044, 3790),
    (4044, 3820),
    (4045, 3850),
    (4046, 3881),
    (4047, 3911),
    (4047, 3941),
    (4048, 3972),
    (4049, 4002),
    (4049, 4032),
    (4050, 4063),
    (4051, 4093),
    (4052, 4123),
    (4052, 4154),
    (4053, 4184),
    (4054, 4215),
    (4055, 4245),
    (4055, 4275),
    (4056, 4306),
    (4057, 4336),
    (4058, 4367),
    (4059, 4397),
    (4060, 4428),
    (4061, 4458),
    (4061, 4488),
    (4062, 4519),
    (4063, 4549),
    (4064, 4580),
    (4065, 4610),
    (4066, 4641),
    (4067, 4671),
    (4068, 4702),
    (4069, 4732),
    (4070, 4763),
    (4071, 4793),
    (4072, 4824),
    (4073, 4854),
    (4074, 4885),
    (4075, 4916),
    (4076, 4946),
    (4077, 4977),
    (4078, 5007),
    (4079, 5038),
    (4080, 5068),
    (4081, 5099),
    (4082, 5130),
    (4083, 5160),
    (4084, 5191),
    (4085, 5221),
    (4086, 5252),
    (4087, 5283),
    (4089, 5313),
    (4090, 5344),
    (4091, 5375),
    (4092, 5405),
    (4093, 5436),
    (4094, 5467),
    (4096, 5497),
    (4097, 5528),
    (4098, 5559),
    (4099, 5589),
    (4100, 5620),
    (4102, 5651),
    (4103, 5681),
    (4104, 5712),
    (4105, 5743),
    (4106, 5774),
    (4108, 5804),
    (4109, 5835),
    (4110, 5866),
    (4112, 5897),
    (4113, 5927),
    (4114, 5958),
    (4115, 5989),
    (4117, 6020),
    (4118, 6050),
    (4119, 6081),
    (4121, 6112),
    (4122, 6143),
    (4123, 6174),
    (4125, 6205),
    (4126, 6235),
    (4128, 6266),
    (4129, 6297),
    (4130, 6328),
    (4132, 6359),
    (4133, 6390),
    (4135, 6421),
    (4136, 6452),
    (4138, 6483),
    (4139, 6514),
    (4141, 6545),
    (4142, 6576),
    (4144, 6607),
    (4145, 6638),
    (4147, 6669),
    (4148, 6700),
    (4150, 6731),
    (4151, 6762),
    (4153, 6793),
    (4154, 6824),
    (4156, 6855),
    (4158, 6886),
    (4159, 6918),
    (4161, 6949),
    (4163, 6980),
    (4164, 7011),
    (4166, 7043),
    (4168, 7074),
    (4169, 7105),
    (4171, 7136),
    (4173, 7168),
    (4175, 7199),
    (4176, 7230),
    (4178, 7262),
    (4180, 7293),
    (4182, 7324),
    (4184, 7356),
    (4185, 7387),
    (4187, 7418),
    (4189, 7450),
    (4191, 7481),
    (4193, 7513),
    (4195, 7544),
    (4197, 7576),
    (4199, 7607),
    (4201, 7639),
    (4202, 7670),
    (4204, 7702),
    (4206, 7733),
    (4208, 7765),
    (4210, 7796),
    (4212, 7828),
    (4214, 7859),
    (4216, 7891),
    (4218, 7922),
    (4220, 7954),
    (4222, 7986),
    (4224, 8017),
    (4226, 8049),
    (4228, 8081),
    (4230, 8112),
    (4232, 8144),
    (4234, 8176),
    (4236, 8207),
    (4238, 8239),
    (4241, 8271),
    (4243, 8303),
    (4245, 8335),
    (4248, 8367),
    (4250, 8398),
    (4253, 8430),
    (4255, 8462),
    (4258, 8494),
    (4261, 8526),
    (4263, 8558),
    (4266, 8590),
    (4269, 8622),
    (4272, 8654),
    (4275, 8686),
];

const PRO_X_WIRELESS_GHUB_DESCENDING: &[(u16, u16)] = &[
    (4273, 8717),
    (4271, 8748),
    (4271, 8778),
    (4264, 8808),
    (4265, 8836),
    (4265, 8864),
    (4263, 8892),
    (4262, 8919),
    (4257, 8946),
    (4258, 8971),
    (4257, 8997),
    (4257, 9022),
    (4254, 9046),
    (4250, 9070),
    (4251, 9094),
    (4249, 9117),
    (4249, 9139),
    (4247, 9162),
    (4248, 9184),
    (4242, 9205),
    (4243, 9226),
    (4243, 9247),
    (4241, 9267),
    (4241, 9287),
    (4241, 9306),
    (4241, 9326),
    (4238, 9345),
    (4234, 9364),
    (4234, 9382),
    (4234, 9399),
    (4234, 9417),
    (4234, 9434),
    (4232, 9452),
    (4232, 9469),
    (4232, 9485),
    (4232, 9502),
    (4227, 9517),
    (4227, 9533),
    (4227, 9548),
    (4227, 9563),
    (4227, 9578),
    (4225, 9593),
    (4224, 9608),
    (4225, 9622),
    (4224, 9636),
    (4224, 9650),
    (4223, 9664),
    (4222, 9677),
    (4219, 9690),
    (4219, 9702),
    (4219, 9715),
    (4219, 9727),
    (4219, 9740),
    (4219, 9752),
    (4219, 9764),
    (4218, 9775),
    (4218, 9787),
    (4218, 9798),
    (4218, 9809),
    (4214, 9821),
    (4212, 9831),
    (4212, 9841),
    (4212, 9851),
    (4213, 9862),
    (4211, 9871),
    (4212, 9881),
    (4212, 9891),
    (4211, 9901),
    (4210, 9910),
    (4210, 9919),
    (4210, 9928),
    (4209, 9937),
    (4209, 9946),
    (4212, 9954),
    (4209, 9963),
    (4209, 9972),
    (4207, 9980),
    (4206, 9988),
    (4208, 9995),
];

impl VoltageCurve {
    fn points(self) -> &'static [(u16, u8)] {
        match self {
            Self::SolaarLiIon => SOLAAR_LIION,
            Self::HeadsetControlG633 => HEADSETCONTROL_G633,
            Self::HeadsetControlG533 => HEADSETCONTROL_G533,
            Self::HeadsetControlG535 => HEADSETCONTROL_G535,
            Self::HeadsetControlGPro => HEADSETCONTROL_GPRO,
            Self::ProXWirelessGhub => PRO_X_WIRELESS_GHUB,
        }
    }

    fn charging(self) -> Option<&'static ChargingCurve> {
        match self {
            Self::ProXWirelessGhub => Some(&PRO_X_WIRELESS_GHUB_CHARGING),
            Self::SolaarLiIon
            | Self::HeadsetControlG633
            | Self::HeadsetControlG533
            | Self::HeadsetControlG535
            | Self::HeadsetControlGPro => None,
        }
    }
}

pub fn percent(curve: VoltageCurve, mv: u16) -> u8 {
    let points = curve.points();
    let (top_mv, top_pct) = points[0];
    if mv >= top_mv {
        return top_pct;
    }
    for pair in points.windows(2) {
        let ((v_hi, p_hi), (v_lo, p_lo)) = (pair[0], pair[1]);
        if mv >= v_lo {
            let pct = u32::from(p_lo)
                + u32::from(p_hi - p_lo) * u32::from(mv - v_lo) / u32::from(v_hi - v_lo);
            return u8::try_from(pct.min(100)).unwrap_or(100);
        }
    }
    0
}

pub fn curve_by_name(name: &str) -> Option<VoltageCurve> {
    match name {
        "pro-x-wireless-ghub" => Some(VoltageCurve::ProXWirelessGhub),
        "headsetcontrol-g633" => Some(VoltageCurve::HeadsetControlG633),
        "headsetcontrol-g533" => Some(VoltageCurve::HeadsetControlG533),
        "headsetcontrol-g535" => Some(VoltageCurve::HeadsetControlG535),
        "headsetcontrol-gpro" => Some(VoltageCurve::HeadsetControlGPro),
        _ => None,
    }
}

fn ascending_soc(points: &[(u16, u16)], mv: u16) -> u16 {
    let Some(i) = points.iter().position(|&(v, _)| v >= mv) else {
        return points.last().map_or(0, |&(_, soc)| soc);
    };
    let (v_hi, soc_hi) = points[i];
    if v_hi == mv {
        return soc_hi;
    }
    let Some(&(v_lo, soc_lo)) = i.checked_sub(1).and_then(|j| points.get(j)) else {
        return 0;
    };
    let soc = u32::from(soc_lo)
        + u32::from(soc_hi - soc_lo) * u32::from(mv - v_lo) / u32::from(v_hi - v_lo);
    u16::try_from(soc).unwrap_or(soc_hi)
}

fn topping_soc(points: &[(u16, u16)], mv: u16) -> u16 {
    let Some((&(mut v_hi, mut soc_lo), rest)) = points.split_first() else {
        return 0;
    };
    if mv >= v_hi {
        return soc_lo;
    }
    for &(v, soc) in rest {
        if v >= v_hi {
            continue;
        }
        if mv >= v {
            let soc = u32::from(soc_lo)
                + u32::from(soc - soc_lo) * u32::from(v_hi - mv) / u32::from(v_hi - v);
            return u16::try_from(soc).unwrap_or(soc_lo);
        }
        (v_hi, soc_lo) = (v, soc);
    }
    soc_lo
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Charging {
    level: u8,

    peak_mv: u16,

    topping: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChargeTrack {
    before: Option<u8>,

    charging: Option<Charging>,

    cap: Option<u8>,
}

impl ChargeTrack {
    pub fn percent(&mut self, curve: VoltageCurve, mv: u16, charge: Charge) -> u8 {
        let Some(table) = curve.charging() else {
            *self = Self::default();
            return percent(curve, mv);
        };
        match charge {
            Charge::Charging => self.charging_percent(table, mv),
            Charge::Full => {
                *self = Self {
                    before: Some(100),
                    ..Self::default()
                };
                100
            }
            _ => {
                if let Some(ended) = self.charging.take() {
                    self.cap = Some(ended.level);
                }
                let mut level = percent(curve, mv);
                match self.cap {
                    Some(cap) if level > cap => level = cap,
                    _ => self.cap = None,
                }
                self.before = Some(level);
                level
            }
        }
    }

    fn charging_percent(&mut self, table: &ChargingCurve, mv: u16) -> u8 {
        let lowest_topping_mv = table.descending.iter().map(|&(v, _)| v).min();
        if self.charging.is_some_and(|c| {
            c.peak_mv >= table.peak_region_mv && lowest_topping_mv.is_some_and(|low| mv < low)
        }) {
            self.charging = None;
        }
        self.cap = None;
        let before = self.before.take();
        let c = self.charging.get_or_insert_with(|| Charging {
            level: before.unwrap_or(0),
            peak_mv: 0,
            topping: false,
        });
        if mv > c.peak_mv {
            c.peak_mv = mv;
        } else if c.peak_mv >= table.peak_region_mv && c.peak_mv - mv >= table.topping_fall_mv {
            c.topping = true;
        }
        let soc = if c.topping {
            topping_soc(table.descending, mv)
        } else {
            ascending_soc(table.ascending, mv)
        };
        c.level = c
            .level
            .max(u8::try_from((soc / 100).min(100)).unwrap_or(100));
        c.level
    }

    pub fn reset(&mut self) {
        *self = Self {
            before: self.before,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(curve: VoltageCurve, cases: &[(u16, u8)]) {
        for &(mv, want) in cases {
            assert_eq!(percent(curve, mv), want, "{curve:?} at {mv} mV");
        }
    }

    #[test]
    fn solaar_liion_points() {
        check(
            VoltageCurve::SolaarLiIon,
            &[
                (5000, 100),
                (4186, 100),
                (4028, 85),
                (3811, 50),
                (3700, 16),
                (3500, 0),
                (3499, 0),
            ],
        );
    }

    #[test]
    fn headsetcontrol_g633_points() {
        check(
            VoltageCurve::HeadsetControlG633,
            &[
                (4200, 100),
                (4100, 100),
                (4000, 86),
                (3850, 60),
                (3150, 0),
                (3100, 0),
            ],
        );
    }

    #[test]
    fn prox_ghub_points() {
        check(
            VoltageCurve::ProXWirelessGhub,
            &[
                (4102, 100),
                (3993, 90),
                (3838, 70),
                (3758, 50),
                (3661, 20),
                (3293, 0),
                (3292, 0),
                (3971, 87),
                (3828, 68),
                (3819, 66),
            ],
        );
    }

    fn track(curve: VoltageCurve, readings: &[(u16, Charge)]) -> Vec<u8> {
        let mut t = ChargeTrack::default();
        readings
            .iter()
            .map(|&(mv, charge)| t.percent(curve, mv, charge))
            .collect()
    }

    #[test]
    fn prox_charging_uses_ascending_curve() {
        use Charge::Charging;
        let prox = VoltageCurve::ProXWirelessGhub;

        assert_eq!(track(prox, &[(4085, Charging)]), [52]);

        assert_eq!(track(prox, &[(4110, Charging)]), [58]);

        assert_eq!(track(prox, &[(4052, Charging)]), [41]);

        assert_eq!(track(prox, &[(4016, Charging)]), [23]);

        assert_eq!(track(prox, &[(3714, Charging)]), [1]);

        assert_eq!(track(prox, &[(4300, Charging)]), [86]);

        assert_eq!(track(prox, &[(3400, Charging)]), [0]);
    }

    #[test]
    fn prox_topping_uses_descending_curve() {
        use Charge::Charging;

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[
                    (4085, Charging),
                    (4258, Charging),
                    (4232, Charging),
                    (4214, Charging)
                ]
            ),
            [52, 84, 94, 98]
        );
    }

    #[test]
    fn prox_start_mid_charge_reads_ascending_until_a_fall_from_the_peak() {
        use Charge::Charging;

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[(4232, Charging), (4258, Charging), (4232, Charging)]
            ),
            [81, 84, 94]
        );
    }

    #[test]
    fn prox_topping_stays_on_a_rise() {
        use Charge::Charging;

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[(4300, Charging), (4290, Charging), (4300, Charging)]
            ),
            [86, 87, 87]
        );
    }

    #[test]
    fn prox_topping_needs_a_10_mv_fall_from_the_peak() {
        use Charge::Charging;

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[
                    (4256, Charging),
                    (4255, Charging),
                    (4260, Charging),
                    (4250, Charging)
                ]
            ),
            [84, 84, 85, 90]
        );
    }

    #[test]
    fn prox_charge_starts_at_the_level_before_it_and_never_drops() {
        use Charge::{Charging, Discharging};

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[
                    (3802, Discharging),
                    (3800, Charging),
                    (4135, Charging),
                    (4138, Charging),
                    (4100, Charging)
                ]
            ),
            [63, 63, 64, 64, 64]
        );
    }

    #[test]
    fn prox_charge_without_a_known_start_follows_the_curve_and_never_drops() {
        use Charge::Charging;
        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[(3714, Charging), (4232, Charging), (4200, Charging)]
            ),
            [1, 81, 81]
        );
    }

    #[test]
    fn prox_after_unplug_stays_at_the_charge_level_until_the_voltage_settles() {
        use Charge::{Charging, Discharging};

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[
                    (4122, Charging),
                    (4130, Charging),
                    (4132, Discharging),
                    (3802, Discharging),
                    (3790, Discharging)
                ]
            ),
            [61, 63, 63, 63, 60]
        );
    }

    #[test]
    fn prox_charging_below_the_topping_table_after_a_peak_is_a_new_charge() {
        use Charge::Charging;

        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[(4258, Charging), (4240, Charging), (3714, Charging)]
            ),
            [84, 92, 1]
        );
    }

    #[test]
    fn prox_reset_forgets_the_charge_but_keeps_an_unused_start_level() {
        use Charge::{Charging, Discharging};
        let prox = VoltageCurve::ProXWirelessGhub;
        let mut t = ChargeTrack::default();
        assert_eq!(t.percent(prox, 4258, Charging), 84);
        t.reset();
        assert_eq!(t.percent(prox, 3714, Charging), 1);

        let mut t = ChargeTrack::default();
        assert_eq!(t.percent(prox, 3802, Discharging), 63);
        t.reset();
        assert_eq!(t.percent(prox, 3800, Charging), 63);
    }

    #[test]
    fn prox_full_is_100_and_discharging_uses_discharge_curve() {
        assert_eq!(
            track(
                VoltageCurve::ProXWirelessGhub,
                &[(4085, Charge::Discharging), (4085, Charge::Full)]
            ),
            [98, 100]
        );
    }

    #[test]
    fn curves_without_charging_table_keep_discharge_curve_while_charging() {
        for curve in [VoltageCurve::HeadsetControlG633, VoltageCurve::SolaarLiIon] {
            for charge in [Charge::Charging, Charge::Full] {
                assert_eq!(
                    track(curve, &[(4000, charge)]),
                    [percent(curve, 4000)],
                    "{curve:?} {charge:?}"
                );
            }
        }
    }

    #[test]
    fn names_resolve() {
        assert_eq!(
            curve_by_name("pro-x-wireless-ghub"),
            Some(VoltageCurve::ProXWirelessGhub)
        );
        assert_eq!(
            curve_by_name("headsetcontrol-g633"),
            Some(VoltageCurve::HeadsetControlG633)
        );
        assert_eq!(
            curve_by_name("headsetcontrol-g533"),
            Some(VoltageCurve::HeadsetControlG533)
        );
        assert_eq!(
            curve_by_name("headsetcontrol-g535"),
            Some(VoltageCurve::HeadsetControlG535)
        );
        assert_eq!(
            curve_by_name("headsetcontrol-gpro"),
            Some(VoltageCurve::HeadsetControlGPro)
        );
        assert_eq!(curve_by_name("nonexistent"), None);
        check(
            VoltageCurve::HeadsetControlG533,
            &[(4200, 100), (3850, 50), (3330, 0)],
        );
        check(
            VoltageCurve::HeadsetControlG535,
            &[(4175, 100), (3817, 50), (3310, 0)],
        );
        check(
            VoltageCurve::HeadsetControlGPro,
            &[(4150, 100), (3830, 50), (3320, 0)],
        );
    }
}
