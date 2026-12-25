//! Native GPUI PCB Calculator (`pcb_calculator` parity).
//!
//! Pure-Rust engineering solvers matching KiCad 10.99's `pcb_calculator`:
//! - **Track Width:** IPC-2152 Brooks & Adam fit (`WidthFromCurrent` / `CurrentFromWidth`),
//!   DC resistance, voltage drop, and power loss.
//! - **Transmission Line:** Microstrip (Hammerstad-Jensen) & Stripline (IPC-2141A) $Z_0$,
//!   effective $\varepsilon_r$, propagation delay, and target-$Z_0$ width synthesis.
//! - **Via Size:** Cylindrical plating cross-section, DC & thermal resistance, IPC-2221 ampacity,
//!   parasitic capacitance, inductance, rise-time degradation, and reactance.
//! - **Electrical Spacing:** IPC-2221C (Dec 2023) Table 6-1 minimum clearances across all 8
//!   conductor categories (`B1`–`B5`, `A6`–`A8`) including the `> 500 V` linear slope.
//! - **Regulator / Attenuators:** E12/E24/E96 resistor divider pair finder and RF Pi / Tee /
//!   Bridged-Tee / Resistive Splitter attenuator calculators.

use std::f64::consts::PI;

use gpui::prelude::*;
use gpui::{
    App, Context, FocusHandle, Focusable, KeyDownEvent, Render, SharedString, Window, div, px,
};

use crate::theme::Theme;
use crate::ui::icons::{Icon, icon};

const MIL_IN_MM: f64 = 0.0254;
const MM_IN_M: f64 = 1e-3;
const COPPER_RESISTIVITY: f64 = 1.72e-8; // Ohm * m
const COPPER_THERMAL_RESISTIVITY: f64 = 2.49e-3; // m * K / W
const SPEED_OF_LIGHT_MM_PER_PS: f64 = 0.299_792_458; // mm / ps

// ---- 1. Track Width (IPC-2152 Brooks & Adam)

#[derive(Clone, Copy, Debug)]
struct BaCoeffs {
    k: f64,
    a: f64,
    b: f64,
    c: f64,
}

const EXTERNAL_COEFFS: BaCoeffs = BaCoeffs { k: 215.3, a: 2.0, b: -1.15, c: -1.0 };
const INTERNAL_HALF_OZ_COEFFS: BaCoeffs = BaCoeffs { k: 120.0, a: 2.0, b: -1.10, c: -1.52 };
const INTERNAL_1OZ_COEFFS: BaCoeffs = BaCoeffs { k: 200.0, a: 1.9, b: -1.10, c: -1.52 };
const INTERNAL_2OZ_COEFFS: BaCoeffs = BaCoeffs { k: 300.0, a: 2.0, b: -1.15, c: -1.52 };
const INTERNAL_3OZ_COEFFS: BaCoeffs = BaCoeffs { k: 262.5, a: 1.9, b: -1.15, c: -1.52 };

const HALF_OZ_MILS: f64 = 0.689;
const ONE_OZ_MILS: f64 = 1.378;
const TWO_OZ_MILS: f64 = 2.756;
const THREE_OZ_MILS: f64 = 4.134;

fn ba_coeffs(internal: bool, thickness_mils: f64) -> BaCoeffs {
    if !internal {
        return EXTERNAL_COEFFS;
    }
    if thickness_mils < (HALF_OZ_MILS + ONE_OZ_MILS) * 0.5 {
        INTERNAL_HALF_OZ_COEFFS
    } else if thickness_mils < (ONE_OZ_MILS + TWO_OZ_MILS) * 0.5 {
        INTERNAL_1OZ_COEFFS
    } else if thickness_mils < (TWO_OZ_MILS + THREE_OZ_MILS) * 0.5 {
        INTERNAL_2OZ_COEFFS
    } else {
        INTERNAL_3OZ_COEFFS
    }
}

/// IPC-2152 Brooks & Adam track width (in mm) from current (A), copper thickness (mm), and ΔT (°C).
pub fn track_width_mm_from_current(
    current_a: f64,
    thickness_mm: f64,
    delta_t_c: f64,
    internal: bool,
) -> Option<f64> {
    if current_a <= 0.0 || thickness_mm <= 0.0 || delta_t_c <= 0.0 {
        return None;
    }
    let th_mils = thickness_mm / MIL_IN_MM;
    let k = ba_coeffs(internal, th_mils);
    let denom = k.k * current_a.powf(k.a) * th_mils.powf(k.c);
    let w_mils = (delta_t_c / denom).powf(1.0 / k.b);
    w_mils.is_finite().then_some(w_mils * MIL_IN_MM)
}

/// IPC-2152 Brooks & Adam ampacity (A) from track width (mm), copper thickness (mm), and ΔT (°C).
pub fn track_current_from_width_mm(
    width_mm: f64,
    thickness_mm: f64,
    delta_t_c: f64,
    internal: bool,
) -> Option<f64> {
    if width_mm <= 0.0 || thickness_mm <= 0.0 || delta_t_c <= 0.0 {
        return None;
    }
    let w_mils = width_mm / MIL_IN_MM;
    let th_mils = thickness_mm / MIL_IN_MM;
    let k = ba_coeffs(internal, th_mils);
    let denom = k.k * w_mils.powf(k.b) * th_mils.powf(k.c);
    let current = (delta_t_c / denom).powf(1.0 / k.a);
    current.is_finite().then_some(current)
}

#[derive(Clone, Copy, Debug)]
pub struct TrackWidthResult {
    pub ext_width_mm: f64,
    pub ext_area_mm2: f64,
    pub ext_resistance_ohm: f64,
    pub ext_vdrop_v: f64,
    pub ext_power_w: f64,
    pub int_width_mm: f64,
    pub int_area_mm2: f64,
    pub int_resistance_ohm: f64,
    pub int_vdrop_v: f64,
    pub int_power_w: f64,
}

pub fn solve_track_width(
    current_a: f64,
    delta_t_c: f64,
    length_mm: f64,
    ext_thickness_mm: f64,
    int_thickness_mm: f64,
) -> Option<TrackWidthResult> {
    if length_mm < 0.0 {
        return None;
    }
    let ext_w = track_width_mm_from_current(current_a, ext_thickness_mm, delta_t_c, false)?;
    let int_w = track_width_mm_from_current(current_a, int_thickness_mm, delta_t_c, true)?;
    let ext_area = ext_w * ext_thickness_mm;
    let int_area = int_w * int_thickness_mm;
    let len_m = length_mm * MM_IN_M;
    let ext_r = COPPER_RESISTIVITY * len_m / (ext_area * 1e-6);
    let int_r = COPPER_RESISTIVITY * len_m / (int_area * 1e-6);
    let ext_v = current_a * ext_r;
    let int_v = current_a * int_r;
    Some(TrackWidthResult {
        ext_width_mm: ext_w,
        ext_area_mm2: ext_area,
        ext_resistance_ohm: ext_r,
        ext_vdrop_v: ext_v,
        ext_power_w: current_a * ext_v,
        int_width_mm: int_w,
        int_area_mm2: int_area,
        int_resistance_ohm: int_r,
        int_vdrop_v: int_v,
        int_power_w: current_a * int_v,
    })
}

// ---- 2. Transmission Line (Microstrip & Stripline)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslineKind {
    Microstrip,
    Stripline,
}

#[derive(Clone, Copy, Debug)]
pub struct TranslineResult {
    pub z0_ohm: f64,
    pub er_eff: f64,
    pub delay_ps_per_mm: f64,
    pub width_for_target_z0_mm: Option<f64>,
}

fn delta_u_thickness(u: f64, t_h: f64, er: f64) -> f64 {
    if t_h <= 0.0 {
        return 0.0;
    }
    let th = (6.517 * u).sqrt().tanh();
    let du1 = (t_h / PI) * (1.0 + (4.0 * std::f64::consts::E) * th * th / t_h).ln();
    0.5 * du1 * (1.0 + 1.0 / (er - 1.0).max(0.0).sqrt().cosh())
}

fn z0_homogeneous(u: f64) -> f64 {
    const ZF0: f64 = 376.730_313_412;
    let fu = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
    (ZF0 / (2.0 * PI)) * (fu / u + (1.0 + (2.0 / u).powi(2)).sqrt()).ln()
}

/// Hammerstad-Jensen quasistatic microstrip characteristic impedance and effective permittivity,
/// matching KiCad's `common/transline_calculations/microstrip.cpp` (open cover).
pub fn microstrip_z0(width_mm: f64, height_mm: f64, thickness_mm: f64, er: f64) -> Option<(f64, f64)> {
    if width_mm <= 0.0 || height_mm <= 0.0 || thickness_mm < 0.0 || er < 1.0 {
        return None;
    }
    let u0 = width_mm / height_mm;
    let t_h = thickness_mm / height_mm;

    let du1 = delta_u_thickness(u0, t_h, 1.0);
    let z0_h_1 = z0_homogeneous(u0 + du1);

    let dur = delta_u_thickness(u0, t_h, er);
    let u = u0 + dur;
    let z0_h_r = z0_homogeneous(u);

    let u4 = u.powi(4);
    let a = 1.0
        + (1.0 / 49.0) * ((u4 + (u / 52.0).powi(2)) / (u4 + 0.432)).ln()
        + (1.0 / 18.7) * (1.0 + (u / 18.1).powi(3)).ln();
    let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
    let q_inf = (1.0 + 10.0 / u).powf(-a * b);
    let q_t = (2.0 * std::f64::consts::LN_2 / PI) * (t_h / u.sqrt());
    let q = q_inf - q_t;

    let er_eff_t = 0.5 * (er + 1.0) + 0.5 * q * (er - 1.0);
    if er_eff_t <= 0.0 {
        return None;
    }
    let er_eff = er_eff_t * (z0_h_1 / z0_h_r).powi(2);
    let z0 = z0_h_r / er_eff_t.sqrt();
    (z0.is_finite() && er_eff.is_finite()).then_some((z0, er_eff))
}

/// Centered stripline characteristic impedance (IPC-2141A / Cohn approximation).
pub fn stripline_z0(width_mm: f64, total_height_mm: f64, thickness_mm: f64, er: f64) -> Option<(f64, f64)> {
    if width_mm <= 0.0 || total_height_mm <= thickness_mm || thickness_mm < 0.0 || er < 1.0 {
        return None;
    }
    let we = width_mm;
    let arg = (4.0 * total_height_mm) / (PI * (0.67 * we + 0.8 * thickness_mm));
    if arg <= 1.0 {
        return None;
    }
    let z0 = (60.0 / er.sqrt()) * arg.ln();
    z0.is_finite().then_some((z0, er))
}

/// Solves for trace width (mm) that achieves `target_z0` via monotonic bisection.
pub fn solve_transline_width(
    kind: TranslineKind,
    target_z0: f64,
    height_mm: f64,
    thickness_mm: f64,
    er: f64,
) -> Option<f64> {
    if target_z0 <= 1.0 || height_mm <= 0.0 || er < 1.0 {
        return None;
    }
    let eval = |w: f64| match kind {
        TranslineKind::Microstrip => microstrip_z0(w, height_mm, thickness_mm, er).map(|(z, _)| z),
        TranslineKind::Stripline => stripline_z0(w, height_mm, thickness_mm, er).map(|(z, _)| z),
    };
    let mut lo = 0.005;
    let mut hi = height_mm * 50.0;
    let z_lo = eval(lo)?;
    let z_hi = eval(hi).unwrap_or(0.0);
    if target_z0 > z_lo || target_z0 < z_hi {
        return None;
    }
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        match eval(mid) {
            Some(z) if z > target_z0 => lo = mid,
            Some(_) => hi = mid,
            None => hi = mid,
        }
    }
    Some(0.5 * (lo + hi))
}

pub fn solve_transline(
    kind: TranslineKind,
    width_mm: f64,
    height_mm: f64,
    thickness_mm: f64,
    er: f64,
    target_z0: f64,
) -> Option<TranslineResult> {
    let (z0, er_eff) = match kind {
        TranslineKind::Microstrip => microstrip_z0(width_mm, height_mm, thickness_mm, er)?,
        TranslineKind::Stripline => stripline_z0(width_mm, height_mm, thickness_mm, er)?,
    };
    let delay_ps_per_mm = er_eff.sqrt() / SPEED_OF_LIGHT_MM_PER_PS;
    let width_for_target_z0_mm = solve_transline_width(kind, target_z0, height_mm, thickness_mm, er);
    Some(TranslineResult {
        z0_ohm: z0,
        er_eff,
        delay_ps_per_mm,
        width_for_target_z0_mm,
    })
}

// ---- 3. Via Size (matching KiCad `panel_via_size.cpp`)

#[derive(Clone, Copy, Debug)]
pub struct ViaSizeResult {
    pub resistance_ohm: f64,
    pub voltage_drop_v: f64,
    pub power_loss_w: f64,
    pub ampacity_a: f64,
    pub thermal_resistance_c_per_w: f64,
    pub capacitance_pf: Option<f64>,
    pub rise_time_deg_ps: Option<f64>,
    pub inductance_nh: f64,
    pub reactance_ohm: f64,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_via_size(
    hole_dia_mm: f64,
    plating_mm: f64,
    length_mm: f64,
    pad_dia_mm: f64,
    clearance_dia_mm: f64,
    z0_ohm: f64,
    current_a: f64,
    er: f64,
    delta_t_c: f64,
    rise_time_ns: f64,
) -> Option<ViaSizeResult> {
    if hole_dia_mm <= 0.0
        || plating_mm <= 0.0
        || length_mm <= 0.0
        || pad_dia_mm <= 0.0
        || er < 1.0
        || delta_t_c <= 0.0
        || rise_time_ns <= 0.0
    {
        return None;
    }
    let hole_m = hole_dia_mm * MM_IN_M;
    let plate_m = plating_mm * MM_IN_M;
    let len_m = length_mm * MM_IN_M;
    let pad_m = pad_dia_mm * MM_IN_M;
    let clear_m = clearance_dia_mm * MM_IN_M;

    let area_m2 = PI * (hole_m + plate_m) * plate_m;
    let resistance_ohm = COPPER_RESISTIVITY * len_m / area_m2;
    let thermal_resistance_c_per_w = COPPER_THERMAL_RESISTIVITY * len_m / area_m2;
    let voltage_drop_v = current_a * resistance_ohm;
    let power_loss_w = current_a * voltage_drop_v;

    let mil_m = MIL_IN_MM * MM_IN_M;
    let area_mil2 = area_m2 / (mil_m * mil_m);
    let ampacity_a = 0.048 * delta_t_c.powf(0.44) * area_mil2.powf(0.725);

    let (capacitance_pf, rise_time_deg_ps) = if clear_m > pad_m {
        // Equation 7.6 in [7]: 55.51 pF/m * er * len_m * pad_m / (clear_m - pad_m) -> pF.
        let c_pf = 55.51 * er * len_m * pad_m / (clear_m - pad_m);
        // Equation 7.8 in [7]: 2.2 * C(pF) * Z0(Ohm) / 2 -> ps.
        let deg_ps = 2.2 * c_pf * z0_ohm * 0.5;
        (Some(c_pf), Some(deg_ps))
    } else {
        (None, None)
    };

    // Equation 7.9: 200 * len_m * (ln(4 * len_m / hole_m) + 1) in nH (200 nH/m * m = nH).
    let inductance_nh = 200.0 * len_m * ((4.0 * len_m / hole_m).ln() + 1.0);
    // Equation 7.11: PI * L / Tr (nH / ns = Ohm).
    let reactance_ohm = PI * inductance_nh / rise_time_ns;

    Some(ViaSizeResult {
        resistance_ohm,
        voltage_drop_v,
        power_loss_w,
        ampacity_a,
        thermal_resistance_c_per_w,
        capacitance_pf,
        rise_time_deg_ps,
        inductance_nh,
        reactance_ohm,
    })
}

// ---- 4. Electrical Spacing (IPC-2221C Dec 2023, exact KiCad table)

pub const IPC2221_LABELS: [&str; 8] = [
    "B1 — Internal conductors",
    "B2 — External uncoated (<= 3050 m)",
    "B3 — External uncoated (> 3050 m / vacuum)",
    "B4 — External permanent polymer coating",
    "B5 — External conformal coating",
    "A6 — Component leads, conformal coated",
    "A7 — Component leads, uncoated (<= 3050 m)",
    "A8 — Component leads, uncoated (> 3050 m)",
];

const IPC2221_TABLE_MM: [[f64; 8]; 10] = [
    [0.05, 0.1, 0.1, 0.075, 0.075, 0.13, 0.13, 0.13],     // 0..=15 V
    [0.05, 0.1, 0.1, 0.075, 0.075, 0.13, 0.25, 0.25],     // 16..=30 V
    [0.1, 0.64, 0.64, 0.3, 0.13, 0.13, 0.4, 0.8],         // 31..=50 V
    [0.1, 0.64, 1.5, 0.3, 0.13, 0.13, 0.5, 1.0],          // 51..=100 V
    [0.2, 0.64, 3.2, 0.8, 0.4, 0.4, 0.8, 1.6],            // 101..=150 V
    [0.2, 1.25, 3.2, 0.8, 0.4, 0.4, 0.8, 1.6],            // 151..=170 V
    [0.2, 1.25, 6.4, 0.8, 0.4, 0.4, 0.8, 1.6],            // 171..=250 V
    [0.2, 1.25, 12.5, 0.8, 0.4, 0.4, 0.8, 1.6],           // 251..=300 V
    [0.25, 2.5, 12.5, 1.6, 0.8, 0.8, 1.5, 3.0],           // 301..=500 V
    [0.0025, 0.005, 0.025, 0.00305, 0.00305, 0.00305, 0.00305, 0.0061], // > 500 V slope (mm/V)
];

/// Returns IPC-2221C minimum clearance (mm) across `[B1, B2, B3, B4, B5, A6, A7, A8]`.
pub fn ipc2221_spacing_mm(voltage_v: f64) -> [f64; 8] {
    let v = voltage_v.abs();
    if v <= 15.0 {
        IPC2221_TABLE_MM[0]
    } else if v <= 30.0 {
        IPC2221_TABLE_MM[1]
    } else if v <= 50.0 {
        IPC2221_TABLE_MM[2]
    } else if v <= 100.0 {
        IPC2221_TABLE_MM[3]
    } else if v <= 150.0 {
        IPC2221_TABLE_MM[4]
    } else if v <= 170.0 {
        IPC2221_TABLE_MM[5]
    } else if v <= 250.0 {
        IPC2221_TABLE_MM[6]
    } else if v <= 300.0 {
        IPC2221_TABLE_MM[7]
    } else if v <= 500.0 {
        IPC2221_TABLE_MM[8]
    } else {
        let extra = v - 500.0;
        let mut out = IPC2221_TABLE_MM[8];
        for i in 0..8 {
            out[i] += extra * IPC2221_TABLE_MM[9][i];
        }
        out
    }
}

// ---- 5. E-Series Regulator Divider & RF Attenuators

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ESeries {
    E12,
    E24,
    E96,
}

const E12_BASE: &[f64] = &[1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];
const E24_BASE: &[f64] = &[
    1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0,
    3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.2, 6.8, 7.5, 8.2, 9.1,
];

fn eseries_decades(series: ESeries) -> Vec<f64> {
    let base: Vec<f64> = match series {
        ESeries::E12 => E12_BASE.to_vec(),
        ESeries::E24 => E24_BASE.to_vec(),
        ESeries::E96 => (0..96)
            .map(|i| (10.0f64.powf(i as f64 / 96.0) * 100.0).round() / 100.0)
            .collect(),
    };
    let mut vals = Vec::with_capacity(base.len() * 4);
    for exp in [1_000.0, 10_000.0, 100_000.0] {
        for &b in &base {
            vals.push(b * exp);
        }
    }
    vals
}

#[derive(Clone, Copy, Debug)]
pub struct RegulatorResult {
    pub r1_ohm: f64,
    pub r2_ohm: f64,
    pub vout_actual_v: f64,
    pub error_pct: f64,
}

/// Finds the closest standard E-series `(R1, R2)` pair for $V_{\text{out}} = V_{\text{ref}} (1 + R_1 / R_2)$.
pub fn solve_regulator_divider(
    vref_v: f64,
    vout_target_v: f64,
    series: ESeries,
) -> Option<RegulatorResult> {
    if vref_v <= 0.0 || vout_target_v <= vref_v {
        return None;
    }
    let vals = eseries_decades(series);
    let mut best: Option<RegulatorResult> = None;
    for &r2 in &vals {
        let r1_ideal = r2 * (vout_target_v / vref_v - 1.0);
        // Binary search closest R1 in sorted `vals`.
        let idx = vals.partition_point(|&v| v < r1_ideal);
        for cand_idx in [idx.saturating_sub(1), idx.min(vals.len() - 1)] {
            let r1 = vals[cand_idx];
            let vout = vref_v * (1.0 + r1 / r2);
            let err = ((vout - vout_target_v) / vout_target_v) * 100.0;
            if best.is_none_or(|b| err.abs() < b.error_pct.abs()) {
                best = Some(RegulatorResult {
                    r1_ohm: r1,
                    r2_ohm: r2,
                    vout_actual_v: vout,
                    error_pct: err,
                });
            }
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttenuatorKind {
    Pi,
    Tee,
    BridgedTee,
    Splitter,
}

#[derive(Clone, Copy, Debug)]
pub struct AttenuatorResult {
    pub r1_ohm: f64,
    pub r2_ohm: f64,
    pub r3_ohm: Option<f64>,
}

/// Solves RF attenuator resistor values matching KiCad's `attenuator_classes.cpp`.
pub fn solve_attenuator(
    kind: AttenuatorKind,
    att_db: f64,
    zin_ohm: f64,
    zout_ohm: f64,
) -> Option<AttenuatorResult> {
    if zin_ohm <= 0.0 || zout_ohm <= 0.0 {
        return None;
    }
    match kind {
        AttenuatorKind::Splitter => Some(AttenuatorResult {
            r1_ohm: zout_ohm / 3.0,
            r2_ohm: zout_ohm / 3.0,
            r3_ohm: Some(zout_ohm / 3.0),
        }),
        AttenuatorKind::BridgedTee => {
            if att_db <= 0.0 {
                return None;
            }
            let l = 10.0f64.powf(att_db / 20.0);
            if l <= 1.0 {
                return None;
            }
            Some(AttenuatorResult {
                r1_ohm: zout_ohm * (l - 1.0),
                r2_ohm: zout_ohm / (l - 1.0),
                r3_ohm: None,
            })
        }
        AttenuatorKind::Pi => {
            if att_db <= 0.0 {
                return None;
            }
            let l = 10.0f64.powf(att_db / 10.0);
            let a = (l + 1.0) / (l - 1.0);
            let r2 = ((l - 1.0) * 0.5) * (zin_ohm * zout_ohm / l).sqrt();
            let r1_inv = (a / zin_ohm) - (1.0 / r2);
            let r3_inv = (a / zout_ohm) - (1.0 / r2);
            if r1_inv <= 0.0 || r3_inv <= 0.0 {
                return None;
            }
            Some(AttenuatorResult {
                r1_ohm: 1.0 / r1_inv,
                r2_ohm: r2,
                r3_ohm: Some(1.0 / r3_inv),
            })
        }
        AttenuatorKind::Tee => {
            if att_db <= 0.0 {
                return None;
            }
            let l = 10.0f64.powf(att_db / 10.0);
            let a = (l + 1.0) / (l - 1.0);
            let r2 = (2.0 * (l * zin_ohm * zout_ohm).sqrt()) / (l - 1.0);
            let r1 = zin_ohm * a - r2;
            let r3 = zout_ohm * a - r2;
            if r1 <= 0.0 || r3 <= 0.0 {
                return None;
            }
            Some(AttenuatorResult {
                r1_ohm: r1,
                r2_ohm: r2,
                r3_ohm: Some(r3),
            })
        }
    }
}

// ---- GPUI Interactive PCB Calculator View

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcTab {
    TrackWidth,
    Transline,
    ViaSize,
    Spacing,
    RegulatorAtten,
}

impl CalcTab {
    const ALL: [Self; 5] = [
        Self::TrackWidth,
        Self::Transline,
        Self::ViaSize,
        Self::Spacing,
        Self::RegulatorAtten,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::TrackWidth => "Track Width",
            Self::Transline => "TransLine",
            Self::ViaSize => "Via Size",
            Self::Spacing => "Spacing",
            Self::RegulatorAtten => "Reg / RF",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldId {
    // Track width
    TwCurrent,
    TwDeltaT,
    TwLength,
    TwExtTh,
    TwIntTh,
    // Transline
    TlWidth,
    TlHeight,
    TlThickness,
    TlEr,
    TlTargetZ0,
    // Via size
    ViaHole,
    ViaPlate,
    ViaLen,
    ViaPad,
    ViaClear,
    ViaZ0,
    ViaCurrent,
    ViaEr,
    ViaDeltaT,
    ViaRiseNs,
    // Spacing
    SpVoltage,
    // Regulator & Attenuator
    RegVref,
    RegVout,
    AttDb,
    AttZin,
    AttZout,
}

pub struct PcbCalculatorView {
    tab: CalcTab,
    theme: Theme,
    focus: FocusHandle,
    active_field: Option<FieldId>,

    // Track width inputs
    tw_current: String,
    tw_delta_t: String,
    tw_length: String,
    tw_ext_th: String,
    tw_int_th: String,

    // Transline inputs
    tl_kind: TranslineKind,
    tl_width: String,
    tl_height: String,
    tl_thickness: String,
    tl_er: String,
    tl_target_z0: String,

    // Via size inputs
    via_hole: String,
    via_plate: String,
    via_len: String,
    via_pad: String,
    via_clear: String,
    via_z0: String,
    via_current: String,
    via_er: String,
    via_delta_t: String,
    via_rise_ns: String,

    // Spacing inputs
    sp_voltage: String,

    // Regulator & Attenuator inputs
    reg_vref: String,
    reg_vout: String,
    reg_series: ESeries,
    att_kind: AttenuatorKind,
    att_db: String,
    att_zin: String,
    att_zout: String,
}

impl Focusable for PcbCalculatorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PcbCalculatorView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            tab: CalcTab::TrackWidth,
            theme: Theme::default(),
            focus: cx.focus_handle(),
            active_field: None,

            tw_current: "1.0".into(),
            tw_delta_t: "10.0".into(),
            tw_length: "25.4".into(),
            tw_ext_th: "0.035".into(),
            tw_int_th: "0.035".into(),

            tl_kind: TranslineKind::Microstrip,
            tl_width: "0.35".into(),
            tl_height: "0.20".into(),
            tl_thickness: "0.035".into(),
            tl_er: "4.5".into(),
            tl_target_z0: "50.0".into(),

            via_hole: "0.4".into(),
            via_plate: "0.035".into(),
            via_len: "1.6".into(),
            via_pad: "0.6".into(),
            via_clear: "1.0".into(),
            via_z0: "50.0".into(),
            via_current: "1.0".into(),
            via_er: "4.5".into(),
            via_delta_t: "10.0".into(),
            via_rise_ns: "1.0".into(),

            sp_voltage: "48.0".into(),

            reg_vref: "1.25".into(),
            reg_vout: "3.3".into(),
            reg_series: ESeries::E24,
            att_kind: AttenuatorKind::Pi,
            att_db: "6.0".into(),
            att_zin: "50.0".into(),
            att_zout: "50.0".into(),
        }
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    fn field_mut(&mut self, id: FieldId) -> &mut String {
        match id {
            FieldId::TwCurrent => &mut self.tw_current,
            FieldId::TwDeltaT => &mut self.tw_delta_t,
            FieldId::TwLength => &mut self.tw_length,
            FieldId::TwExtTh => &mut self.tw_ext_th,
            FieldId::TwIntTh => &mut self.tw_int_th,
            FieldId::TlWidth => &mut self.tl_width,
            FieldId::TlHeight => &mut self.tl_height,
            FieldId::TlThickness => &mut self.tl_thickness,
            FieldId::TlEr => &mut self.tl_er,
            FieldId::TlTargetZ0 => &mut self.tl_target_z0,
            FieldId::ViaHole => &mut self.via_hole,
            FieldId::ViaPlate => &mut self.via_plate,
            FieldId::ViaLen => &mut self.via_len,
            FieldId::ViaPad => &mut self.via_pad,
            FieldId::ViaClear => &mut self.via_clear,
            FieldId::ViaZ0 => &mut self.via_z0,
            FieldId::ViaCurrent => &mut self.via_current,
            FieldId::ViaEr => &mut self.via_er,
            FieldId::ViaDeltaT => &mut self.via_delta_t,
            FieldId::ViaRiseNs => &mut self.via_rise_ns,
            FieldId::SpVoltage => &mut self.sp_voltage,
            FieldId::RegVref => &mut self.reg_vref,
            FieldId::RegVout => &mut self.reg_vout,
            FieldId::AttDb => &mut self.att_db,
            FieldId::AttZin => &mut self.att_zin,
            FieldId::AttZout => &mut self.att_zout,
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.active_field else {
            return;
        };
        let m = &e.keystroke.modifiers;
        let ctrl = m.secondary();
        match e.keystroke.key.as_str() {
            "escape" | "enter" => self.active_field = None,
            "backspace" => {
                self.field_mut(field).pop();
            }
            "v" if ctrl => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let s = self.field_mut(field);
                    s.clear();
                    s.push_str(t.trim());
                }
            }
            _ if !m.control && !m.alt && !m.platform && !m.function => {
                if let Some(ch) = e.keystroke.key_char.as_deref() {
                    if ch
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'))
                    {
                        self.field_mut(field).push_str(ch);
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn parse_f64_opt(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn fmt_ohm(v: f64) -> String {
    if v >= 1_000_000.0 {
        format!("{:.3} MΩ", v / 1_000_000.0)
    } else if v >= 1_000.0 {
        format!("{:.3} kΩ", v / 1_000.0)
    } else if v < 0.01 {
        format!("{:.3} mΩ", v * 1_000.0)
    } else {
        format!("{:.3} Ω", v)
    }
}

impl Render for PcbCalculatorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let active_field = self.active_field;

        let input_row = |id_tag: &'static str,
                         field: FieldId,
                         label: &'static str,
                         val: &str,
                         unit: &'static str,
                         cx: &mut Context<Self>| {
            let editing = active_field == Some(field);
            let shown = if editing { format!("{val}|") } else { val.to_owned() };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_size(px(11.)).text_color(t.dim()).child(label))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(id_tag)
                                .w(px(110.))
                                .px_2()
                                .py(px(3.))
                                .cursor_text()
                                .bg(t.bg())
                                .border_1()
                                .border_color(if editing { t.accent() } else { t.line() })
                                .text_size(px(11.))
                                .text_color(t.text())
                                .child(SharedString::from(shown))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus.focus(window);
                                    this.active_field = Some(field);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .w(px(36.))
                                .text_size(px(10.))
                                .text_color(t.faint())
                                .child(unit),
                        ),
                )
        };

        let result_row = |label: &'static str, val: String| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .py(px(2.))
                .border_b_1()
                .border_color(t.line())
                .child(div().text_size(px(11.)).text_color(t.dim()).child(label))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(t.accent())
                        .child(SharedString::from(val)),
                )
        };

        let body = match self.tab {
            CalcTab::TrackWidth => {
                let res = (|| {
                    solve_track_width(
                        parse_f64_opt(&self.tw_current)?,
                        parse_f64_opt(&self.tw_delta_t)?,
                        parse_f64_opt(&self.tw_length)?,
                        parse_f64_opt(&self.tw_ext_th)?,
                        parse_f64_opt(&self.tw_int_th)?,
                    )
                })();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(input_row("tw-i", FieldId::TwCurrent, "Current", &self.tw_current, "A", cx))
                    .child(input_row("tw-dt", FieldId::TwDeltaT, "Temp rise (ΔT)", &self.tw_delta_t, "°C", cx))
                    .child(input_row("tw-len", FieldId::TwLength, "Track length", &self.tw_length, "mm", cx))
                    .child(input_row("tw-eth", FieldId::TwExtTh, "External copper", &self.tw_ext_th, "mm", cx))
                    .child(input_row("tw-ith", FieldId::TwIntTh, "Internal copper", &self.tw_int_th, "mm", cx))
                    .child(div().h(px(6.)))
                    .when_some(res, |d, r| {
                        d.child(result_row("External width", format!("{:.3} mm ({:.1} mil)", r.ext_width_mm, r.ext_width_mm / MIL_IN_MM)))
                            .child(result_row("External resistance", fmt_ohm(r.ext_resistance_ohm)))
                            .child(result_row("External drop / power", format!("{:.3} V · {:.3} W", r.ext_vdrop_v, r.ext_power_w)))
                            .child(result_row("Internal width", format!("{:.3} mm ({:.1} mil)", r.int_width_mm, r.int_width_mm / MIL_IN_MM)))
                            .child(result_row("Internal resistance", fmt_ohm(r.int_resistance_ohm)))
                            .child(result_row("Internal drop / power", format!("{:.3} V · {:.3} W", r.int_vdrop_v, r.int_power_w)))
                    })
                    .when(res.is_none(), |d| {
                        d.child(div().text_size(px(11.)).text_color(t.warn()).child("Enter positive current, copper thickness, and ΔT"))
                    })
            }
            CalcTab::Transline => {
                let res = (|| {
                    solve_transline(
                        self.tl_kind,
                        parse_f64_opt(&self.tl_width)?,
                        parse_f64_opt(&self.tl_height)?,
                        parse_f64_opt(&self.tl_thickness)?,
                        parse_f64_opt(&self.tl_er)?,
                        parse_f64_opt(&self.tl_target_z0)?,
                    )
                })();
                let is_ms = self.tl_kind == TranslineKind::Microstrip;
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("tl-ms")
                                    .px_2()
                                    .py(px(3.))
                                    .cursor_pointer()
                                    .bg(if is_ms { t.active() } else { t.raise() })
                                    .border_1()
                                    .border_color(if is_ms { t.accent() } else { t.line() })
                                    .text_size(px(11.))
                                    .child("Microstrip")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tl_kind = TranslineKind::Microstrip;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("tl-sl")
                                    .px_2()
                                    .py(px(3.))
                                    .cursor_pointer()
                                    .bg(if !is_ms { t.active() } else { t.raise() })
                                    .border_1()
                                    .border_color(if !is_ms { t.accent() } else { t.line() })
                                    .text_size(px(11.))
                                    .child("Stripline")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tl_kind = TranslineKind::Stripline;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(input_row("tl-w", FieldId::TlWidth, "Trace width (W)", &self.tl_width, "mm", cx))
                    .child(input_row("tl-h", FieldId::TlHeight, if is_ms { "Dielectric height (H)" } else { "Plane spacing (B)" }, &self.tl_height, "mm", cx))
                    .child(input_row("tl-t", FieldId::TlThickness, "Copper thickness (T)", &self.tl_thickness, "mm", cx))
                    .child(input_row("tl-er", FieldId::TlEr, "Dielectric εr", &self.tl_er, "", cx))
                    .child(input_row("tl-z0", FieldId::TlTargetZ0, "Target Z0", &self.tl_target_z0, "Ω", cx))
                    .child(div().h(px(6.)))
                    .when_some(res, |d, r| {
                        d.child(result_row("Characteristic Z0", format!("{:.2} Ω", r.z0_ohm)))
                            .child(result_row("Effective εr", format!("{:.3}", r.er_eff)))
                            .child(result_row("Propagation delay", format!("{:.2} ps/mm", r.delay_ps_per_mm)))
                            .child(result_row(
                                "Width for target Z0",
                                r.width_for_target_z0_mm
                                    .map(|w| format!("{w:.4} mm ({:.2} mil)", w / MIL_IN_MM))
                                    .unwrap_or_else(|| "Out of range".into()),
                            ))
                    })
                    .when(res.is_none(), |d| {
                        d.child(div().text_size(px(11.)).text_color(t.warn()).child("Invalid transmission line geometry or εr < 1"))
                    })
            }
            CalcTab::ViaSize => {
                let res = (|| {
                    solve_via_size(
                        parse_f64_opt(&self.via_hole)?,
                        parse_f64_opt(&self.via_plate)?,
                        parse_f64_opt(&self.via_len)?,
                        parse_f64_opt(&self.via_pad)?,
                        parse_f64_opt(&self.via_clear)?,
                        parse_f64_opt(&self.via_z0)?,
                        parse_f64_opt(&self.via_current)?,
                        parse_f64_opt(&self.via_er)?,
                        parse_f64_opt(&self.via_delta_t)?,
                        parse_f64_opt(&self.via_rise_ns)?,
                    )
                })();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(input_row("v-hole", FieldId::ViaHole, "Finished hole", &self.via_hole, "mm", cx))
                    .child(input_row("v-plate", FieldId::ViaPlate, "Plating thickness", &self.via_plate, "mm", cx))
                    .child(input_row("v-len", FieldId::ViaLen, "Via length", &self.via_len, "mm", cx))
                    .child(input_row("v-pad", FieldId::ViaPad, "Pad diameter", &self.via_pad, "mm", cx))
                    .child(input_row("v-clr", FieldId::ViaClear, "Antipad / clearance", &self.via_clear, "mm", cx))
                    .child(input_row("v-z0", FieldId::ViaZ0, "Line Z0", &self.via_z0, "Ω", cx))
                    .child(input_row("v-i", FieldId::ViaCurrent, "Current", &self.via_current, "A", cx))
                    .child(input_row("v-er", FieldId::ViaEr, "Dielectric εr", &self.via_er, "", cx))
                    .child(input_row("v-dt", FieldId::ViaDeltaT, "Temp rise (ΔT)", &self.via_delta_t, "°C", cx))
                    .child(input_row("v-tr", FieldId::ViaRiseNs, "Pulse rise time", &self.via_rise_ns, "ns", cx))
                    .child(div().h(px(4.)))
                    .when_some(res, |d, r| {
                        d.child(result_row("Via DC resistance", fmt_ohm(r.resistance_ohm)))
                            .child(result_row("Estimated ampacity", format!("{:.2} A", r.ampacity_a)))
                            .child(result_row("Thermal resistance", format!("{:.1} °C/W", r.thermal_resistance_c_per_w)))
                            .child(result_row("Inductance / reactance", format!("{:.3} nH · {:.3} Ω", r.inductance_nh, r.reactance_ohm)))
                            .child(result_row(
                                "Capacitance / rise deg.",
                                match (r.capacitance_pf, r.rise_time_deg_ps) {
                                    (Some(c), Some(deg)) => format!("{c:.3} pF · {deg:.2} ps"),
                                    _ => "Clearance <= Pad".into(),
                                },
                            ))
                    })
            }
            CalcTab::Spacing => {
                let parsed = parse_f64_opt(&self.sp_voltage).filter(|&v| v >= 0.0);
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(input_row("sp-v", FieldId::SpVoltage, "Peak working voltage", &self.sp_voltage, "V", cx))
                    .child(div().h(px(4.)));
                if let Some(v) = parsed {
                    let vals = ipc2221_spacing_mm(v);
                    for (label, mm) in IPC2221_LABELS.iter().zip(vals) {
                        col = col.child(result_row(label, format!("{mm:.3} mm ({:.1} mil)", mm / MIL_IN_MM)));
                    }
                } else {
                    col = col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.warn())
                            .child("Enter a valid non-negative working voltage (V)"),
                    );
                }
                col
            }
            CalcTab::RegulatorAtten => {
                let reg = (|| {
                    solve_regulator_divider(
                        parse_f64_opt(&self.reg_vref)?,
                        parse_f64_opt(&self.reg_vout)?,
                        self.reg_series,
                    )
                })();
                let att_db_enabled = self.att_kind != AttenuatorKind::Splitter;
                let att_zin_enabled = matches!(self.att_kind, AttenuatorKind::Pi | AttenuatorKind::Tee);
                let att = (|| {
                    let zout = parse_f64_opt(&self.att_zout)?;
                    let zin = if att_zin_enabled { parse_f64_opt(&self.att_zin)? } else { zout };
                    let db = if att_db_enabled { parse_f64_opt(&self.att_db)? } else { 6.0 };
                    solve_attenuator(self.att_kind, db, zin, zout)
                })();
                let locked_row = |label: &'static str, val: String, unit: &'static str| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_size(px(11.)).text_color(t.faint()).child(label))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .w(px(110.))
                                        .px_2()
                                        .py(px(3.))
                                        .bg(t.panel())
                                        .border_1()
                                        .border_color(t.line())
                                        .text_size(px(11.))
                                        .text_color(t.faint())
                                        .child(SharedString::from(val)),
                                )
                                .child(
                                    div()
                                        .w(px(36.))
                                        .text_size(px(10.))
                                        .text_color(t.faint())
                                        .child(unit),
                                ),
                        )
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("REGULATOR FEEDBACK DIVIDER (E-SERIES)"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children([
                                ("E12", ESeries::E12),
                                ("E24", ESeries::E24),
                                ("E96", ESeries::E96),
                            ].into_iter().map(|(lbl, ser)| {
                                let sel = self.reg_series == ser;
                                div()
                                    .id(lbl)
                                    .px_2()
                                    .py(px(2.))
                                    .cursor_pointer()
                                    .bg(if sel { t.active() } else { t.raise() })
                                    .border_1()
                                    .border_color(if sel { t.accent() } else { t.line() })
                                    .text_size(px(10.))
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reg_series = ser;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(input_row("r-vref", FieldId::RegVref, "Vref", &self.reg_vref, "V", cx))
                    .child(input_row("r-vout", FieldId::RegVout, "Target Vout", &self.reg_vout, "V", cx))
                    .when_some(reg, |d, r| {
                        d.child(result_row("R1 / R2", format!("{} / {}", fmt_ohm(r.r1_ohm), fmt_ohm(r.r2_ohm))))
                            .child(result_row("Actual Vout (error)", format!("{:.4} V ({:+.2}%)", r.vout_actual_v, r.error_pct)))
                    })
                    .child(div().h(px(6.)))
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("RF ATTENUATOR"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children([
                                ("Pi", AttenuatorKind::Pi),
                                ("Tee", AttenuatorKind::Tee),
                                ("Bridged-Tee", AttenuatorKind::BridgedTee),
                                ("Splitter", AttenuatorKind::Splitter),
                            ].into_iter().map(|(lbl, kind)| {
                                let sel = self.att_kind == kind;
                                div()
                                    .id(lbl)
                                    .px_2()
                                    .py(px(2.))
                                    .cursor_pointer()
                                    .bg(if sel { t.active() } else { t.raise() })
                                    .border_1()
                                    .border_color(if sel { t.accent() } else { t.line() })
                                    .text_size(px(10.))
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.att_kind = kind;
                                        if kind == AttenuatorKind::Splitter {
                                            this.att_db = "6.0".into();
                                            this.att_zin = this.att_zout.clone();
                                            if matches!(this.active_field, Some(FieldId::AttDb | FieldId::AttZin)) {
                                                this.active_field = None;
                                            }
                                        } else if kind == AttenuatorKind::BridgedTee {
                                            this.att_zin = this.att_zout.clone();
                                            if this.active_field == Some(FieldId::AttZin) {
                                                this.active_field = None;
                                            }
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(if att_db_enabled {
                        input_row("a-db", FieldId::AttDb, "Attenuation", &self.att_db, "dB", cx)
                    } else {
                        locked_row("Attenuation (fixed)", "6.0".into(), "dB")
                    })
                    .child(if att_zin_enabled {
                        input_row("a-zin", FieldId::AttZin, "Zin", &self.att_zin, "Ω", cx)
                    } else {
                        locked_row("Zin (= Zout)", self.att_zout.clone(), "Ω")
                    })
                    .child(input_row("a-zout", FieldId::AttZout, "Zout", &self.att_zout, "Ω", cx))
                    .when_some(att, |d, a| {
                        d.child(result_row("R1 / R2", format!("{} / {}", fmt_ohm(a.r1_ohm), fmt_ohm(a.r2_ohm))))
                            .when_some(a.r3_ohm, |d, r3| d.child(result_row("R3", fmt_ohm(r3))))
                    })
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.panel())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .px_3()
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(t.bg())
                    .border_b_1()
                    .border_color(t.line())
                    .child(icon(Icon::Rules).size(px(14.)).text_color(t.accent()))
                    .child("PCB Calculator"),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .gap_1()
                    .border_b_1()
                    .border_color(t.line())
                    .children(CalcTab::ALL.into_iter().map(|tab| {
                        let selected = self.tab == tab;
                        div()
                            .id(tab.label())
                            .px_2()
                            .py(px(3.))
                            .cursor_pointer()
                            .bg(if selected { t.active() } else { t.raise() })
                            .border_1()
                            .border_color(if selected { t.accent() } else { t.line() })
                            .text_size(px(11.))
                            .text_color(if selected { t.accent() } else { t.dim() })
                            .child(tab.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = tab;
                                this.active_field = None;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("pcb-calc-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc2152_track_width_and_current_round_trip_matches_kicad() {
        // 1 A, 1 oz (0.035 mm), dT = 10 C: IPC-2152 Brooks & Adam exact values (~0.277 mm ext, ~0.248 mm int)
        // and both round-trip back to 1.0 A.
        let ext_w = track_width_mm_from_current(1.0, 0.035, 10.0, false).unwrap();
        let int_w = track_width_mm_from_current(1.0, 0.035, 10.0, true).unwrap();
        assert!((ext_w - 0.2774).abs() < 0.002, "unexpected ext width {ext_w}");
        assert!((int_w - 0.2484).abs() < 0.002, "unexpected int width {int_w}");
        let ext_i = track_current_from_width_mm(ext_w, 0.035, 10.0, false).unwrap();
        let int_i = track_current_from_width_mm(int_w, 0.035, 10.0, true).unwrap();
        assert!((ext_i - 1.0).abs() < 1e-9);
        assert!((int_i - 1.0).abs() < 1e-9);

        let r = solve_track_width(1.0, 10.0, 25.4, 0.035, 0.035).unwrap();
        assert!(r.ext_resistance_ohm > 0.0);
        assert!((r.ext_vdrop_v - r.ext_resistance_ohm).abs() < 1e-12);
    }

    #[test]
    fn microstrip_and_stripline_z0_and_width_synthesis_converge() {
        // Forward reference values from compiled KiCad microstrip.cpp (quasistatic, open cover,
        // H=0.2 mm, T=0.035 mm, er=4.5).
        for (w, want_z0, want_er_eff) in [
            (0.020, 130.048_087_676_103, 2.357_234_057_167),
            (0.300, 54.870_275_232_919, 3.089_569_713_464),
            (0.400, 46.725_845_535_188, 3.201_889_181_878),
        ] {
            let (z0, er_eff) = microstrip_z0(w, 0.20, 0.035, 4.5).unwrap();
            assert!((z0 - want_z0).abs() < 1e-6, "w={w}: got z0={z0}, want {want_z0}");
            assert!((er_eff - want_er_eff).abs() < 1e-6, "w={w}: got er_eff={er_eff}, want {want_er_eff}");
        }

        let ms = solve_transline(TranslineKind::Microstrip, 0.35, 0.20, 0.035, 4.5, 50.0).unwrap();
        let w50 = ms.width_for_target_z0_mm.unwrap();
        let (check_z0, _) = microstrip_z0(w50, 0.20, 0.035, 4.5).unwrap();
        assert!((check_z0 - 50.0).abs() < 1e-4, "synthesized microstrip Z0 = {check_z0}");

        let sl = solve_transline(TranslineKind::Stripline, 0.20, 0.60, 0.035, 4.5, 50.0).unwrap();
        let sw50 = sl.width_for_target_z0_mm.unwrap();
        let (scheck_z0, _) = stripline_z0(sw50, 0.60, 0.035, 4.5).unwrap();
        assert!((scheck_z0 - 50.0).abs() < 1e-4, "synthesized stripline Z0 = {scheck_z0}");

        // Invalid / partial numeric strings must return None rather than silently 0.0.
        assert!(parse_f64_opt("600 V").is_none());
        assert!(parse_f64_opt("6e").is_none());
        assert!(parse_f64_opt("").is_none());
        assert_eq!(parse_f64_opt(" 48.0 "), Some(48.0));
    }

    #[test]
    fn via_size_matches_kicad_defaults_and_guards_antipad_under_pad() {
        let v = solve_via_size(0.4, 0.035, 1.6, 0.6, 1.0, 50.0, 1.0, 4.5, 10.0, 1.0).unwrap();
        assert!(v.resistance_ohm > 0.0005 && v.resistance_ohm < 0.002);
        assert!(v.ampacity_a > 1.0 && v.ampacity_a < 5.0);
        assert!(v.inductance_nh > 0.5 && v.inductance_nh < 2.0);
        assert!(v.capacitance_pf.is_some());

        let no_cap = solve_via_size(0.4, 0.035, 1.6, 1.0, 0.8, 50.0, 1.0, 4.5, 10.0, 1.0).unwrap();
        assert!(no_cap.capacitance_pf.is_none());
    }

    #[test]
    fn ipc2221c_spacing_matches_table_and_above_500v_slope() {
        assert_eq!(ipc2221_spacing_mm(12.0)[0], 0.05);
        assert_eq!(ipc2221_spacing_mm(48.0)[1], 0.64);
        // Example from KiCad's panel_electrical_spacing_ipc2221.cpp comment: 600V B1 = 0.25 + 100 * 0.0025 = 0.50 mm.
        let s600 = ipc2221_spacing_mm(600.0);
        assert!((s600[0] - 0.50).abs() < 1e-9);
        assert!((s600[1] - 3.00).abs() < 1e-9);
    }

    #[test]
    fn regulator_divider_and_rf_attenuators_match_kicad_formulas() {
        let reg = solve_regulator_divider(1.25, 3.3, ESeries::E24).unwrap();
        assert!(reg.error_pct.abs() < 0.5, "vout={} err={}%", reg.vout_actual_v, reg.error_pct);

        // 6 dB 50 Ohm Pi attenuator: R1 = R3 ≈ 150.48 Ohm, R2 ≈ 37.35 Ohm.
        let pi = solve_attenuator(AttenuatorKind::Pi, 6.0, 50.0, 50.0).unwrap();
        assert!((pi.r1_ohm - 150.476).abs() < 0.05, "pi R1 = {}", pi.r1_ohm);
        assert!((pi.r2_ohm - 37.352).abs() < 0.05, "pi R2 = {}", pi.r2_ohm);
        assert!((pi.r3_ohm.unwrap() - pi.r1_ohm).abs() < 1e-9);

        // 6 dB 50 Ohm Tee attenuator: R1 = R3 ≈ 16.61 Ohm, R2 ≈ 66.93 Ohm.
        let tee = solve_attenuator(AttenuatorKind::Tee, 6.0, 50.0, 50.0).unwrap();
        assert!((tee.r1_ohm - 16.614).abs() < 0.05, "tee R1 = {}", tee.r1_ohm);
        assert!((tee.r2_ohm - 66.932).abs() < 0.05, "tee R2 = {}", tee.r2_ohm);

        // Resistive splitter: 50 / 3 = 16.667 Ohm.
        let sp = solve_attenuator(AttenuatorKind::Splitter, 6.0, 50.0, 50.0).unwrap();
        assert!((sp.r1_ohm - 50.0 / 3.0).abs() < 1e-9);
    }
}
