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

use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, ShapedLine, SharedString,
    TextRun, UTF16Selection, Window, div, fill, point, px, size,
};

use super::board_setup::{Clip, TextBox};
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

// ---- Color Code (IEC 60062 4/5/6-band + SMD 3/4-digit & EIA-96)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandCount {
    Four,
    Five,
    Six,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorBand {
    Black,
    Brown,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Violet,
    Grey,
    White,
    Gold,
    Silver,
    None,
}

impl ColorBand {
    const DIGITS: [Self; 10] = [
        Self::Black, Self::Brown, Self::Red, Self::Orange, Self::Yellow,
        Self::Green, Self::Blue, Self::Violet, Self::Grey, Self::White,
    ];
    const MULTIPLIERS: [Self; 12] = [
        Self::Black, Self::Brown, Self::Red, Self::Orange, Self::Yellow,
        Self::Green, Self::Blue, Self::Violet, Self::Grey, Self::White,
        Self::Gold, Self::Silver,
    ];
    const TOLERANCES: [Self; 9] = [
        Self::Brown, Self::Red, Self::Green, Self::Blue, Self::Violet,
        Self::Grey, Self::Gold, Self::Silver, Self::None,
    ];
    const TCRS: [Self; 7] = [
        Self::Brown, Self::Red, Self::Orange, Self::Yellow,
        Self::Blue, Self::Violet, Self::White,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::Brown => "Brown",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Grey => "Grey",
            Self::White => "White",
            Self::Gold => "Gold",
            Self::Silver => "Silver",
            Self::None => "None",
        }
    }

    fn rgb_hex(self) -> u32 {
        match self {
            Self::Black => 0x1e1e1e,
            Self::Brown => 0x7a421d,
            Self::Red => 0xcc2b2b,
            Self::Orange => 0xe67e22,
            Self::Yellow => 0xe5c100,
            Self::Green => 0x2e8b57,
            Self::Blue => 0x2563eb,
            Self::Violet => 0x7c3aed,
            Self::Grey => 0x7b8494,
            Self::White => 0xf2f4f8,
            Self::Gold => 0xc9a227,
            Self::Silver => 0xb4bcc8,
            Self::None => 0x4b5563,
        }
    }

    fn digit(self) -> Option<u32> {
        match self {
            Self::Black => Some(0),
            Self::Brown => Some(1),
            Self::Red => Some(2),
            Self::Orange => Some(3),
            Self::Yellow => Some(4),
            Self::Green => Some(5),
            Self::Blue => Some(6),
            Self::Violet => Some(7),
            Self::Grey => Some(8),
            Self::White => Some(9),
            _ => None,
        }
    }

    fn multiplier(self) -> Option<f64> {
        match self {
            Self::Black => Some(1.0),
            Self::Brown => Some(10.0),
            Self::Red => Some(100.0),
            Self::Orange => Some(1_000.0),
            Self::Yellow => Some(10_000.0),
            Self::Green => Some(100_000.0),
            Self::Blue => Some(1_000_000.0),
            Self::Violet => Some(10_000_000.0),
            Self::Grey => Some(100_000_000.0),
            Self::White => Some(1_000_000_000.0),
            Self::Gold => Some(0.1),
            Self::Silver => Some(0.01),
            Self::None => None,
        }
    }

    fn tolerance_pct(self) -> Option<f64> {
        match self {
            Self::Brown => Some(1.0),
            Self::Red => Some(2.0),
            Self::Green => Some(0.5),
            Self::Blue => Some(0.25),
            Self::Violet => Some(0.1),
            Self::Grey => Some(0.05),
            Self::Gold => Some(5.0),
            Self::Silver => Some(10.0),
            Self::None => Some(20.0),
            _ => None,
        }
    }

    fn tcr_ppm_k(self) -> Option<u32> {
        match self {
            Self::Brown => Some(100),
            Self::Red => Some(50),
            Self::Orange => Some(15),
            Self::Yellow => Some(25),
            Self::Blue => Some(10),
            Self::Violet => Some(5),
            Self::White => Some(1),
            _ => None,
        }
    }

    fn next_in(self, list: &[Self]) -> Self {
        let idx = list.iter().position(|&c| c == self).unwrap_or(0);
        list[(idx + 1) % list.len()]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColorCodeResult {
    pub ohms: f64,
    pub tolerance_pct: f64,
    pub tcr_ppm_k: Option<u32>,
}

pub fn decode_color_code(
    bands: BandCount,
    b1: ColorBand,
    b2: ColorBand,
    b3: ColorBand,
    mult: ColorBand,
    tol: ColorBand,
    tcr: ColorBand,
) -> Option<ColorCodeResult> {
    let d1 = b1.digit()?;
    let d2 = b2.digit()?;
    let sig = match bands {
        BandCount::Four => (d1 * 10 + d2) as f64,
        BandCount::Five | BandCount::Six => (d1 * 100 + d2 * 10 + b3.digit()?) as f64,
    };
    let m = mult.multiplier()?;
    let tolerance_pct = tol.tolerance_pct()?;
    let tcr_ppm_k = if bands == BandCount::Six {
        Some(tcr.tcr_ppm_k()?)
    } else {
        None
    };
    Some(ColorCodeResult { ohms: sig * m, tolerance_pct, tcr_ppm_k })
}

const EIA96_VALUES: [f64; 96] = [
    100., 102., 105., 107., 110., 113., 115., 118., 121., 124., 127., 130.,
    133., 137., 140., 143., 147., 150., 154., 158., 162., 165., 169., 174.,
    178., 182., 187., 191., 196., 200., 205., 210., 215., 221., 226., 232.,
    237., 243., 249., 255., 261., 267., 274., 280., 287., 294., 301., 309.,
    316., 324., 332., 340., 348., 357., 365., 374., 383., 392., 402., 412.,
    422., 432., 442., 453., 464., 475., 487., 499., 511., 523., 536., 549.,
    562., 576., 590., 604., 619., 634., 649., 665., 681., 698., 715., 732.,
    750., 768., 787., 806., 825., 845., 866., 887., 909., 931., 953., 976.,
];

#[derive(Clone, Debug, PartialEq)]
pub struct SmdResistorResult {
    pub ohms: f64,
    pub format: &'static str,
}

/// Decodes all valid interpretations of an SMD resistor marking (3-digit, 4-digit, `R`/`K`/`M` decimal,
/// `0 Ω` jumper, and EIA-96). Markings like `47R` or `68R` match both EIA-96 (`× 0.01`) and R-decimal
/// and return both labeled readings.
pub fn decode_smd_resistor_all(raw: &str) -> Vec<SmdResistorResult> {
    let s = raw.trim().to_ascii_uppercase();
    if s.is_empty() {
        return Vec::new();
    }
    if s.chars().all(|c| c == '0') && s.len() <= 4 {
        return vec![SmdResistorResult { ohms: 0.0, format: "0 Ω jumper" }];
    }
    let mut out = Vec::new();
    // Check EIA-96: 2 digits (01..=96) + multiplier letter (Z, Y, R, X, S, A, B, H, C, D, E, F)
    let bytes = s.as_bytes();
    if bytes.len() == 3 && bytes[0].is_ascii_digit() && bytes[1].is_ascii_digit() && bytes[2].is_ascii_alphabetic() {
        if let Ok(code) = s[0..2].parse::<usize>() {
            if (1..=96).contains(&code) {
                let mult = match bytes[2] as char {
                    'Z' => Some(0.001),
                    'Y' | 'R' => Some(0.01),
                    'X' | 'S' => Some(0.1),
                    'A' => Some(1.0),
                    'B' | 'H' => Some(10.0),
                    'C' => Some(100.0),
                    'D' => Some(1_000.0),
                    'E' => Some(10_000.0),
                    'F' => Some(100_000.0),
                    _ => None,
                };
                if let Some(m) = mult {
                    out.push(SmdResistorResult {
                        ohms: EIA96_VALUES[code - 1] * m,
                        format: "EIA-96 (1%)",
                    });
                }
            }
        }
    }
    // Decimal letter notation: R (ohms), K (kΩ), M (MΩ)
    for (letter, scale, fmt) in [('R', 1.0, "R-decimal"), ('K', 1_000.0, "K-decimal"), ('M', 1_000_000.0, "M-decimal")] {
        if let Some(pos) = s.find(letter) {
            if !s[pos + 1..].contains(letter) {
                let left = &s[..pos];
                let right = &s[pos + 1..];
                if !(left.is_empty() && right.is_empty())
                    && left.chars().all(|c| c.is_ascii_digit())
                    && right.chars().all(|c| c.is_ascii_digit())
                {
                    let num_str = if left.is_empty() {
                        format!("0.{right}")
                    } else if right.is_empty() {
                        left.to_owned()
                    } else {
                        format!("{left}.{right}")
                    };
                    if let Ok(v) = num_str.parse::<f64>() {
                        out.push(SmdResistorResult { ohms: v * scale, format: fmt });
                    }
                }
            }
            break;
        }
    }
    // 3-digit or 4-digit standard SMD
    if out.is_empty() && s.chars().all(|c| c.is_ascii_digit()) && (s.len() == 3 || s.len() == 4) {
        if let (Ok(sig), Ok(exp)) = (s[..s.len() - 1].parse::<f64>(), s[s.len() - 1..].parse::<i32>()) {
            let format = if s.len() == 3 { "3-digit (5%)" } else { "4-digit (1%)" };
            out.push(SmdResistorResult { ohms: sig * 10.0_f64.powi(exp), format });
        }
    }
    out
}

/// Decodes the primary interpretation of an SMD resistor code.
pub fn decode_smd_resistor(raw: &str) -> Option<SmdResistorResult> {
    decode_smd_resistor_all(raw).into_iter().next()
}

// ---- Board Classes & Copper Fusing Current (KiCad panel_board_class.cpp & panel_fusing_current.cpp)

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardClassSpec {
    pub class: u8,
    pub min_track_mm: f64,
    pub min_clearance_mm: f64,
    pub via_diam_diff_mm: Option<f64>,
    pub pad_diam_diff_plated_mm: f64,
    pub pad_diam_diff_unplated_mm: Option<f64>,
}

/// Exact KiCad `panel_board_class.cpp` Classes 1–6 manufacturing minimums.
pub const BOARD_CLASSES: [BoardClassSpec; 6] = [
    BoardClassSpec { class: 1, min_track_mm: 0.80, min_clearance_mm: 0.68, via_diam_diff_mm: None, pad_diam_diff_plated_mm: 1.19, pad_diam_diff_unplated_mm: Some(1.57) },
    BoardClassSpec { class: 2, min_track_mm: 0.50, min_clearance_mm: 0.50, via_diam_diff_mm: None, pad_diam_diff_plated_mm: 0.78, pad_diam_diff_unplated_mm: Some(1.13) },
    BoardClassSpec { class: 3, min_track_mm: 0.31, min_clearance_mm: 0.31, via_diam_diff_mm: Some(0.45), pad_diam_diff_plated_mm: 0.60, pad_diam_diff_unplated_mm: Some(0.90) },
    BoardClassSpec { class: 4, min_track_mm: 0.21, min_clearance_mm: 0.21, via_diam_diff_mm: Some(0.34), pad_diam_diff_plated_mm: 0.49, pad_diam_diff_unplated_mm: None },
    BoardClassSpec { class: 5, min_track_mm: 0.15, min_clearance_mm: 0.15, via_diam_diff_mm: Some(0.24), pad_diam_diff_plated_mm: 0.39, pad_diam_diff_unplated_mm: None },
    BoardClassSpec { class: 6, min_track_mm: 0.12, min_clearance_mm: 0.12, via_diam_diff_mm: Some(0.20), pad_diam_diff_plated_mm: 0.35, pad_diam_diff_unplated_mm: None },
];

#[derive(Clone, Debug, PartialEq)]
pub struct FusingCurrentResult {
    pub fusing_current_a: f64,
    pub area_mm2: f64,
    pub long_time_warning: bool,
}

/// KiCad `panel_fusing_current.cpp` adiabatic copper trace fusing current (Tm = 1084 °C).
pub fn solve_fusing_current(
    width_mm: f64,
    thickness_mm: f64,
    ambient_c: f64,
    time_s: f64,
) -> Option<FusingCurrentResult> {
    const ABS_ZERO: f64 = -273.15;
    const TM_C: f64 = 1084.0;
    if !(width_mm > 0.0 && thickness_mm > 0.0 && time_s > 0.0 && ambient_c > ABS_ZERO && ambient_c < TM_C) {
        return None;
    }
    let area_m2 = (width_mm * 1e-3) * (thickness_mm * 1e-3);
    let latent_heat = 205_350.0;
    let cp = 385.0;
    let density = 8_940.0;
    let volumic_energy = density * ((TM_C - ambient_c) * cp + latent_heat);
    let ra = ((ambient_c - ABS_ZERO - 293.0) * 0.00393 + 1.0) * 1.72e-8;
    let rm = ((TM_C - ABS_ZERO - 293.0) * 0.00393 + 1.0) * 1.72e-8;
    let r_avg = 0.5 * (rm + ra);
    let coeff = volumic_energy / r_avg;
    let fusing_current_a = area_m2 * (coeff / time_s).sqrt();

    let radius_m = (area_m2 / std::f64::consts::PI).sqrt();
    let epsilon = 5.67e-8;
    let sigma = 0.5;
    let tm_kelvin = TM_C - ABS_ZERO;
    let frad = 0.5 * (tm_kelvin + 293.0).powi(3);
    let tau = cp * density * radius_m / (epsilon * sigma * frad * 2.0);
    Some(FusingCurrentResult {
        fusing_current_a,
        area_mm2: width_mm * thickness_mm,
        long_time_warning: 2.0 * time_s >= tau,
    })
}

// ---- IPC-2222B Plated Through-Hole (PTH) Size & Wavelength / Dielectric (KiCad pth_hole_size.cpp & panel_wavelength.cpp)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PthLeadShape {
    Round,
    Square,
    Rectangular,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PthDensityLevel {
    /// Level A (General): min +0.25 mm, max +0.70 mm
    A,
    /// Level B (Moderate): min +0.20 mm, max +0.70 mm
    B,
    /// Level C (High density): min +0.15 mm, max +0.60 mm
    C,
}

impl PthDensityLevel {
    fn min_hole_add_mm(self) -> f64 {
        match self {
            Self::A => 0.25,
            Self::B => 0.20,
            Self::C => 0.15,
        }
    }

    fn max_hole_add_mm(self) -> f64 {
        match self {
            Self::A => 0.70,
            Self::B => 0.70,
            Self::C => 0.60,
        }
    }

    fn min_pad_add_mm(self) -> f64 {
        // IPC-2222 minimum land-to-hole allowance (2 × annular ring + fab allowance)
        match self {
            Self::A => 0.70,
            Self::B => 0.60,
            Self::C => 0.50,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PthRounding {
    Up,
    Nearest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PthHoleResult {
    pub lead_min_mm: f64,
    pub lead_max_mm: f64,
    pub hole_min_mm: f64,
    pub hole_max_mm: f64,
    pub recommended_hole_mm: f64,
    pub recommended_pad_mm: f64,
}

/// KiCad `common/pth_hole_size.cpp` IPC-2222B PTH hole size calculator (exact integer-nm rounding).
pub fn solve_pth_hole_size(
    shape: PthLeadShape,
    level: PthDensityLevel,
    min_x_mm: f64,
    max_x_mm: f64,
    min_y_mm: f64,
    max_y_mm: f64,
    rounding_step_mm: f64,
    rounding: PthRounding,
) -> Option<PthHoleResult> {
    if !(min_x_mm > 0.0 && max_x_mm >= min_x_mm && rounding_step_mm >= 0.0) {
        return None;
    }
    if shape == PthLeadShape::Rectangular && !(min_y_mm > 0.0 && max_y_mm >= min_y_mm) {
        return None;
    }
    const NM_PER_MM: f64 = 1_000_000.0;
    let to_iu = |mm: f64| -> i64 { (mm * NM_PER_MM).round() as i64 };
    let (lead_min_iu, lead_max_iu) = match shape {
        PthLeadShape::Round => (to_iu(min_x_mm), to_iu(max_x_mm)),
        PthLeadShape::Square => (
            to_iu(min_x_mm.hypot(min_x_mm)),
            to_iu(max_x_mm.hypot(max_x_mm)),
        ),
        PthLeadShape::Rectangular => (
            to_iu(min_x_mm.hypot(min_y_mm)),
            to_iu(max_x_mm.hypot(max_y_mm)),
        ),
    };
    let hole_min_iu = lead_min_iu.max(0) * 0 + lead_max_iu + to_iu(level.min_hole_add_mm());
    let hole_max_iu = lead_min_iu + to_iu(level.max_hole_add_mm());
    let mid = (hole_min_iu + hole_max_iu) / 2;
    let step_iu = to_iu(rounding_step_mm);
    let rec_iu = if step_iu <= 0 {
        mid
    } else {
        let mut hole = match rounding {
            PthRounding::Up => (mid + step_iu - 1) / step_iu * step_iu,
            PthRounding::Nearest => (mid + step_iu / 2) / step_iu * step_iu,
        };
        if hole < hole_min_iu {
            hole = (hole_min_iu + step_iu - 1) / step_iu * step_iu;
        }
        hole
    };
    let recommended_hole_mm = rec_iu as f64 / NM_PER_MM;
    let recommended_pad_mm = recommended_hole_mm + level.min_pad_add_mm();
    Some(PthHoleResult {
        lead_min_mm: lead_min_iu as f64 / NM_PER_MM,
        lead_max_mm: lead_max_iu as f64 / NM_PER_MM,
        hole_min_mm: hole_min_iu as f64 / NM_PER_MM,
        hole_max_mm: hole_max_iu as f64 / NM_PER_MM,
        recommended_hole_mm,
        recommended_pad_mm,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct WavelengthResult {
    pub period_ns: f64,
    pub lambda_vac_mm: f64,
    pub lambda_med_mm: f64,
    pub quarter_wave_mm: f64,
    pub velocity_m_s: f64,
    pub velocity_factor: f64,
}

/// KiCad `panel_wavelength.cpp` wavelength / dielectric velocity calculator (`c = 299,792,458 m/s`).
pub fn solve_wavelength(freq_mhz: f64, er: f64, ur: f64) -> Option<WavelengthResult> {
    const SPEED_LIGHT: f64 = 299_792_458.0;
    if !(freq_mhz > 0.0 && er > 0.0 && ur > 0.0) {
        return None;
    }
    let freq_hz = freq_mhz * 1e6;
    let vf = 1.0 / (er * ur).sqrt();
    let velocity_m_s = SPEED_LIGHT * vf;
    let lambda_vac_mm = (SPEED_LIGHT / freq_hz) * 1e3;
    let lambda_med_mm = lambda_vac_mm * vf;
    Some(WavelengthResult {
        period_ns: 1e3 / freq_mhz,
        lambda_vac_mm,
        lambda_med_mm,
        quarter_wave_mm: lambda_med_mm * 0.25,
        velocity_m_s,
        velocity_factor: vf,
    })
}

// ---- GPUI Interactive PCB Calculator View

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcTab {
    TrackWidth,
    Transline,
    ViaSize,
    Spacing,
    RegulatorAtten,
    ColorCode,
    BoardClass,
    PthWavelength,
}

impl CalcTab {
    const ALL: [Self; 8] = [
        Self::TrackWidth,
        Self::Transline,
        Self::ViaSize,
        Self::Spacing,
        Self::RegulatorAtten,
        Self::ColorCode,
        Self::BoardClass,
        Self::PthWavelength,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::TrackWidth => "Track Width",
            Self::Transline => "TransLine",
            Self::ViaSize => "Via Size",
            Self::Spacing => "Spacing",
            Self::RegulatorAtten => "Reg / RF",
            Self::ColorCode => "Color Code",
            Self::BoardClass => "Board Class",
            Self::PthWavelength => "PTH / λ",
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
    // Color Code (SMD)
    SmdCode,
    // Fusing current
    FuseWidth,
    FuseThick,
    FuseAmbient,
    FuseTime,
    // PTH Size & Wavelength
    PthMinX,
    PthMaxX,
    PthMinY,
    PthMaxY,
    PthStep,
    WlFreqMhz,
    WlEr,
    WlUr,
}

pub struct PcbCalculatorView {
    tab: CalcTab,
    theme: Theme,
    focus: FocusHandle,
    active_field: Option<FieldId>,
    /// What is typed in the active field. The field itself always has the same text.
    edit: TextBox,
    /// Where that text was drawn last, for the pointer and an input method.
    drawn: Rc<RefCell<Option<(Point<Pixels>, ShapedLine)>>>,
    /// The fields on the open tab with their units, in the order `Tab` goes through them.
    order: Vec<(FieldId, &'static str)>,
    ime_marked_utf16: usize,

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

    // Color Code & SMD inputs
    cc_bands: BandCount,
    cc_b1: ColorBand,
    cc_b2: ColorBand,
    cc_b3: ColorBand,
    cc_mult: ColorBand,
    cc_tol: ColorBand,
    cc_tcr: ColorBand,
    smd_code: String,

    // Board Classes & Fusing Current inputs
    bc_mil: bool,
    fuse_width: String,
    fuse_thick: String,
    fuse_ambient: String,
    fuse_time: String,

    // PTH Size & Wavelength inputs
    pth_shape: PthLeadShape,
    pth_level: PthDensityLevel,
    pth_rounding: PthRounding,
    pth_min_x: String,
    pth_max_x: String,
    pth_min_y: String,
    pth_max_y: String,
    pth_step: String,
    wl_freq_mhz: String,
    wl_er: String,
    wl_ur: String,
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
            edit: TextBox::default(),
            drawn: Rc::default(),
            order: vec![],
            ime_marked_utf16: 0,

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

            cc_bands: BandCount::Four,
            cc_b1: ColorBand::Yellow,
            cc_b2: ColorBand::Violet,
            cc_b3: ColorBand::Black,
            cc_mult: ColorBand::Red,
            cc_tol: ColorBand::Gold,
            cc_tcr: ColorBand::Brown,
            smd_code: "01C".into(),

            bc_mil: false,
            fuse_width: "0.1".into(),
            fuse_thick: "0.035".into(),
            fuse_ambient: "25".into(),
            fuse_time: "0.01".into(),

            pth_shape: PthLeadShape::Round,
            pth_level: PthDensityLevel::B,
            pth_rounding: PthRounding::Nearest,
            pth_min_x: "0.55".into(),
            pth_max_x: "0.65".into(),
            pth_min_y: "0.55".into(),
            pth_max_y: "0.65".into(),
            pth_step: "0.05".into(),
            wl_freq_mhz: "1000.0".into(),
            wl_er: "4.5".into(),
            wl_ur: "1.0".into(),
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
            FieldId::SmdCode => &mut self.smd_code,
            FieldId::FuseWidth => &mut self.fuse_width,
            FieldId::FuseThick => &mut self.fuse_thick,
            FieldId::FuseAmbient => &mut self.fuse_ambient,
            FieldId::FuseTime => &mut self.fuse_time,
            FieldId::PthMinX => &mut self.pth_min_x,
            FieldId::PthMaxX => &mut self.pth_max_x,
            FieldId::PthMinY => &mut self.pth_min_y,
            FieldId::PthMaxY => &mut self.pth_max_y,
            FieldId::PthStep => &mut self.pth_step,
            FieldId::WlFreqMhz => &mut self.wl_freq_mhz,
            FieldId::WlEr => &mut self.wl_er,
            FieldId::WlUr => &mut self.wl_ur,
        }
    }

    /// Goes to a field with all of it selected, so that the first key replaces it.
    fn open(&mut self, field: FieldId) {
        self.edit = TextBox::line(self.field_mut(field).clone());
        self.active_field = Some(field);
        self.ime_marked_utf16 = 0;
        *self.drawn.borrow_mut() = None;
    }
    fn close(&mut self) {
        self.active_field = None;
        self.ime_marked_utf16 = 0;
    }
    fn store(&mut self) {
        if let Some(field) = self.active_field {
            *self.field_mut(field) = self.edit.text.clone();
        }
    }
    fn insert_text(&mut self, range: Option<std::ops::Range<usize>>, text: &str) -> bool {
        let done = self.active_field.is_some_and(|field| put(&mut self.edit, field, range, text));
        if done {
            self.store();
        }
        done
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.active_field else {
            return;
        };
        let m = &e.keystroke.modifiers;
        let ctrl = m.secondary();
        let plain = !m.control && !m.alt && !m.platform && !m.function;
        match e.keystroke.key.as_str() {
            "escape" | "enter" => self.close(),
            "tab" if plain => {
                if let Some(next) = beside(&self.order, field, m.shift) {
                    self.open(next);
                }
            }
            key if plain || ctrl && is_editing_key(key) => {
                let unit = self.order.iter().find(|f| f.0 == field).map_or("", |f| f.1);
                let typed = e.keystroke.key_char.as_deref().filter(|_| plain).map(|c| filter_calc_input(field, c)).filter(|c| !c.is_empty());
                match self.edit.key(key, ctrl, m.shift, typed.as_deref()) {
                    Some(Clip::Copy(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                    Some(Clip::Paste) => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()).and_then(|t| pasted(field, unit, &t)) {
                            self.edit.insert(&text);
                        }
                    }
                    None => {}
                }
                self.store();
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The place in the active field's text that is under the pointer.
    fn under(&self, at: Point<Pixels>) -> Option<usize> {
        self.drawn.borrow().as_ref().map(|(from, line)| line.closest_index_for_x(at.x - from.x).min(self.edit.text.len()))
    }
    fn press(&mut self, field: FieldId, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        match self.under(e.position).filter(|_| self.active_field == Some(field) && e.click_count == 1) {
            Some(at) => self.edit.go(at, e.modifiers.shift),
            None => self.open(field),
        }
        cx.notify();
    }
    fn pull(&mut self, field: FieldId, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The press that opened the field selected all of it, and a shaky hand is to leave that alone.
        if e.pressed_button != Some(MouseButton::Left) || self.active_field != Some(field) || self.edit.selected() == (0..self.edit.text.len()) {
            return;
        }
        if let Some(at) = self.under(e.position).filter(|at| *at != self.edit.caret) {
            self.edit.go(at, true);
            cx.notify();
        }
    }
}

/// The next field, or the one before, around the ends.
fn beside(order: &[(FieldId, &str)], field: FieldId, back: bool) -> Option<FieldId> {
    let at = order.iter().position(|f| f.0 == field)?;
    let n = order.len();
    Some(order[(at + if back { n - 1 } else { 1 }) % n].0)
}
/// Those that a field takes with Ctrl or Command; all others are for the window.
fn is_editing_key(key: &str) -> bool {
    matches!(key, "a" | "c" | "x" | "v" | "z" | "y" | "left" | "right" | "home" | "end" | "backspace" | "delete")
}
/// What a field takes of the clipboard: a value alone, or with the unit of the field behind it. Any other
/// text is refused, as "500 mA" is not 500 A.
fn pasted(field: FieldId, unit: &str, text: &str) -> Option<String> {
    // The ohm sign and the Greek letter look the same.
    let text = text.trim().replace('\u{2126}', "Ω");
    let value = text.strip_suffix(unit).unwrap_or(&text).trim_end();
    Some(filter_calc_input(field, value)).filter(|v| !v.is_empty() && v == value)
}
/// What is typed or composed, without control characters. Nothing if any of it does not belong in the
/// field, as "0,5" without its comma would be another number.
fn filter_calc_input(field: FieldId, text: &str) -> String {
    let fits = |c: char| match field {
        FieldId::SmdCode => c.is_ascii_alphanumeric(),
        _ => c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'),
    };
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if text.chars().all(fits) { text } else { String::new() }
}
/// Input for the text `edit`, in place of `range` if there is one. It is left as it is, with its selection,
/// if the input does not fit. Empty input clears the range.
fn put(edit: &mut TextBox, field: FieldId, range: Option<std::ops::Range<usize>>, text: &str) -> bool {
    let typed = filter_calc_input(field, text);
    if typed.is_empty() && !(text.is_empty() && range.is_some()) {
        return false;
    }
    if let Some(r) = range {
        edit.go(r.start, false);
        edit.go(r.end, true);
    }
    if typed.is_empty() {
        edit.insert("");
    } else {
        edit.key("", false, false, Some(&typed));
    }
    true
}

impl EntityInputHandler for PcbCalculatorView {
    // All that a field takes is ASCII, so its bytes and UTF-16 units are the same.
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.active_field?;
        let end = range.end.min(self.edit.text.len());
        let range = range.start.min(end)..end;
        *adjusted = Some(range.clone());
        self.edit.text.get(range).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.active_field
            .map(|_| UTF16Selection { range: self.edit.selected(), reversed: self.edit.caret < self.edit.anchor })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (self.active_field.is_some() && self.ime_marked_utf16 > 0).then(|| 0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mark = self.ime_marked_utf16 != 0;
        self.ime_marked_utf16 = 0;
        // What is being composed is not in the text, so a range is only one of the text without it.
        let range = range.filter(|r| !had_mark && r.start <= r.end && r.end <= self.edit.text.len());
        if self.insert_text(range, text) || had_mark {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_field.is_some() {
            self.ime_marked_utf16 = text.encode_utf16().count();
            cx.notify();
        } else if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let caret = self.drawn.borrow().as_ref().map(|(from, line)| from.x + line.x_for_index(self.edit.caret));
        Some(Bounds::new(point(caret.unwrap_or(element_bounds.origin.x), element_bounds.origin.y), size(px(1.), px(18.))))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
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

/// The text in a field with its caret and selection. A text wider than the field shows the part with the caret.
fn draw_edit(edit: &TextBox, bounds: Bounds<Pixels>, t: &Theme, drawn: &RefCell<Option<(Point<Pixels>, ShapedLine)>>, window: &mut Window, cx: &mut App) {
    let (height, inset, font) = (px(14.), px(8.), window.text_style().font());
    let range = edit.selected();
    let run = |len: usize, color: gpui::Rgba| TextRun { len, font: font.clone(), color: color.into(), background_color: None, underline: None, strikethrough: None };
    let runs: Vec<TextRun> = [run(range.start, t.text().into()), run(range.len(), t.on_accent().into()), run(edit.text.len() - range.end, t.text().into())].into_iter().filter(|r| r.len > 0).collect();
    let line = window.text_system().shape_line(edit.text.clone().into(), px(11.), &runs, None);
    let past = (line.x_for_index(edit.caret) + inset * 2. - bounds.size.width).max(px(0.));
    let from = point(bounds.origin.x + inset - past, bounds.origin.y + (bounds.size.height - height) / 2.);
    let x = |at: usize| from.x + line.x_for_index(at);
    if !range.is_empty() {
        window.paint_quad(fill(Bounds::new(point(x(range.start), from.y), size(x(range.end) - x(range.start), height)), t.accent()));
    }
    _ = line.paint(from, height, window, cx);
    window.paint_quad(fill(Bounds::new(point(x(edit.caret), from.y), size(px(1.), height)), t.accent()));
    *drawn.borrow_mut() = Some((from, line));
}

impl Render for PcbCalculatorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        // A button may have set the field that is being typed in.
        if let Some(field) = self.active_field {
            let now = self.field_mut(field).clone();
            if now != self.edit.text {
                self.open(field);
            }
        }
        let active_field = self.active_field;
        let (edit, drawn) = (self.edit.clone(), self.drawn.clone());
        let order = RefCell::new(vec![]);
        let ime_focus_base = self.focus.clone();
        let ime_entity_base = cx.entity();

        let input_row = |id_tag: &'static str,
                         field: FieldId,
                         label: &'static str,
                         val: &str,
                         unit: &'static str,
                         cx: &mut Context<Self>| {
            order.borrow_mut().push((field, unit));
            let editing = active_field == Some(field);
            // While it is typed in, the text is drawn with its caret and selection below. This keeps its height.
            let shown = if editing { "\u{a0}".to_owned() } else { val.to_owned() };
            let (edit, drawn) = (edit.clone(), drawn.clone());
            let ime_focus = ime_focus_base.clone();
            let ime_entity = ime_entity_base.clone();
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
                                .relative()
                                .w(px(110.))
                                .px_2()
                                .py(px(3.))
                                .cursor_text()
                                .bg(t.bg())
                                .border_1()
                                .border_color(if editing { t.accent() } else { t.line() })
                                .text_size(px(11.))
                                .text_color(t.text())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(SharedString::from(shown))
                                .when(editing, |d| {
                                    d.child(
                                        gpui::canvas(
                                            |_, _, _| {},
                                            move |bounds, _, window, cx| {
                                                draw_edit(&edit, bounds, &t, &drawn, window, cx);
                                                window.handle_input(
                                                    &ime_focus,
                                                    ElementInputHandler::new(bounds, ime_entity.clone()),
                                                    cx,
                                                );
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                })
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e, window, cx| this.press(field, e, window, cx)))
                                .on_mouse_move(cx.listener(move |this, e, window, cx| this.pull(field, e, window, cx))),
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
                                            if matches!(this.active_field, Some(FieldId::AttDb | FieldId::AttZin)) {
                                                this.active_field = None;
                                                this.ime_marked_utf16 = 0;
                                            }
                                        } else if kind == AttenuatorKind::BridgedTee {
                                            if this.active_field == Some(FieldId::AttZin) {
                                                this.active_field = None;
                                                this.ime_marked_utf16 = 0;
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
            CalcTab::ColorCode => {
                let cc = decode_color_code(
                    self.cc_bands,
                    self.cc_b1,
                    self.cc_b2,
                    self.cc_b3,
                    self.cc_mult,
                    self.cc_tol,
                    self.cc_tcr,
                );
                let smd = decode_smd_resistor_all(&self.smd_code);
                let band_row = |id: &'static str, label: &'static str, band: ColorBand, on_click: Box<dyn Fn(&mut Self, &mut Context<Self>)>| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_size(px(11.)).text_color(t.dim()).child(label))
                        .child(
                            div()
                                .id(id)
                                .w(px(150.))
                                .px_2()
                                .py(px(3.))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .bg(t.bg())
                                .border_1()
                                .border_color(t.line())
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .w(px(12.))
                                        .h(px(12.))
                                        .bg(gpui::rgb(band.rgb_hex()))
                                        .border_1()
                                        .border_color(t.line()),
                                )
                                .child(band.name())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    on_click(this, cx);
                                    cx.notify();
                                })),
                        )
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("AXIAL RESISTOR COLOR CODE (IEC 60062)"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children([
                                ("4-Band", BandCount::Four),
                                ("5-Band", BandCount::Five),
                                ("6-Band", BandCount::Six),
                            ].into_iter().map(|(lbl, cnt)| {
                                let sel = self.cc_bands == cnt;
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
                                        this.cc_bands = cnt;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(band_row("cc-b1", "Band 1 (click to cycle)", self.cc_b1, Box::new(|this, _| {
                        this.cc_b1 = this.cc_b1.next_in(&ColorBand::DIGITS);
                    })))
                    .child(band_row("cc-b2", "Band 2", self.cc_b2, Box::new(|this, _| {
                        this.cc_b2 = this.cc_b2.next_in(&ColorBand::DIGITS);
                    })))
                    .when(self.cc_bands != BandCount::Four, |d| {
                        d.child(band_row("cc-b3", "Band 3", self.cc_b3, Box::new(|this, _| {
                            this.cc_b3 = this.cc_b3.next_in(&ColorBand::DIGITS);
                        })))
                    })
                    .child(band_row("cc-mult", "Multiplier", self.cc_mult, Box::new(|this, _| {
                        this.cc_mult = this.cc_mult.next_in(&ColorBand::MULTIPLIERS);
                    })))
                    .child(band_row("cc-tol", "Tolerance", self.cc_tol, Box::new(|this, _| {
                        this.cc_tol = this.cc_tol.next_in(&ColorBand::TOLERANCES);
                    })))
                    .when(self.cc_bands == BandCount::Six, |d| {
                        d.child(band_row("cc-tcr", "Temp. coeff. (TCR)", self.cc_tcr, Box::new(|this, _| {
                            this.cc_tcr = this.cc_tcr.next_in(&ColorBand::TCRS);
                        })))
                    })
                    .when_some(cc, |d, r| {
                        let summary = match r.tcr_ppm_k {
                            Some(ppm) => format!("{} ±{}% · {} ppm/K", fmt_ohm(r.ohms), r.tolerance_pct, ppm),
                            None => format!("{} ±{}%", fmt_ohm(r.ohms), r.tolerance_pct),
                        };
                        d.child(result_row("Resistance", summary))
                    })
                    .child(div().h(px(6.)))
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("SMD RESISTOR CODE (3/4-DIGIT, R/K/M, EIA-96)"))
                    .child(input_row("smd-code", FieldId::SmdCode, "Marking", &self.smd_code, "", cx))
                    .child(if smd.is_empty() {
                        div()
                            .text_size(px(11.))
                            .text_color(t.warn())
                            .child("Enter 3/4-digit (472, 1001), R/K/M (4R7), or EIA-96 (01C) code")
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(smd.into_iter().map(|r| result_row(r.format, fmt_ohm(r.ohms))))
                    })
            }
            CalcTab::BoardClass => {
                let unit_label = if self.bc_mil { "mil" } else { "mm" };
                let fmt_dim = |mm: Option<f64>| match mm {
                    Some(v) if self.bc_mil => format!("{:.1}", v / MIL_IN_MM),
                    Some(v) => format!("{v:.2}"),
                    None => "--".into(),
                };
                let fuse = (|| {
                    solve_fusing_current(
                        parse_f64_opt(&self.fuse_width)?,
                        parse_f64_opt(&self.fuse_thick)?,
                        parse_f64_opt(&self.fuse_ambient)?,
                        parse_f64_opt(&self.fuse_time)?,
                    )
                })();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(10.)).text_color(t.faint()).child(format!("PCB BOARD CLASSES ({unit_label})")))
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children([("mm", false), ("mil", true)].into_iter().map(|(lbl, is_mil)| {
                                        let sel = self.bc_mil == is_mil;
                                        div()
                                            .id(lbl)
                                            .px_2()
                                            .py(px(1.))
                                            .cursor_pointer()
                                            .bg(if sel { t.active() } else { t.raise() })
                                            .border_1()
                                            .border_color(if sel { t.accent() } else { t.line() })
                                            .text_size(px(10.))
                                            .child(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.bc_mil = is_mil;
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .text_size(px(10.))
                            .text_color(t.faint())
                            .border_b_1()
                            .border_color(t.line())
                            .pb(px(3.))
                            .child(div().w(px(52.)).child("Class"))
                            .child(div().flex_1().child("Track"))
                            .child(div().flex_1().child("Clear"))
                            .child(div().flex_1().child("Via Δ∅"))
                            .child(div().flex_1().child("Pad(P)"))
                            .child(div().flex_1().child("Pad(NP)")),
                    )
                    .children(BOARD_CLASSES.into_iter().map(|c| {
                        div()
                            .flex()
                            .text_size(px(11.))
                            .py(px(2.))
                            .border_b_1()
                            .border_color(t.line())
                            .child(div().w(px(52.)).text_color(t.dim()).child(format!("Class {}", c.class)))
                            .child(div().flex_1().text_color(t.accent()).child(fmt_dim(Some(c.min_track_mm))))
                            .child(div().flex_1().text_color(t.accent()).child(fmt_dim(Some(c.min_clearance_mm))))
                            .child(div().flex_1().text_color(t.text()).child(fmt_dim(c.via_diam_diff_mm)))
                            .child(div().flex_1().text_color(t.text()).child(fmt_dim(Some(c.pad_diam_diff_plated_mm))))
                            .child(div().flex_1().text_color(t.text()).child(fmt_dim(c.pad_diam_diff_unplated_mm)))
                    }))
                    .child(div().h(px(6.)))
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("COPPER TRACE FUSING CURRENT (ADIABATIC, Tm = 1084 °C)"))
                    .child(input_row("f-w", FieldId::FuseWidth, "Track width", &self.fuse_width, "mm", cx))
                    .child(input_row("f-t", FieldId::FuseThick, "Copper thickness", &self.fuse_thick, "mm", cx))
                    .child(input_row("f-ta", FieldId::FuseAmbient, "Ambient temp.", &self.fuse_ambient, "°C", cx))
                    .child(input_row("f-time", FieldId::FuseTime, "Fusing time", &self.fuse_time, "s", cx))
                    .child(match fuse {
                        Some(r) => div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(result_row("Fusing current", format!("{:.2} A", r.fusing_current_a)))
                            .child(result_row("Cross-section", format!("{:.4} mm²", r.area_mm2)))
                            .when(r.long_time_warning, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(t.warn())
                                        .child("Current calculation is underestimated due to long fusing time."),
                                )
                            }),
                        None => div()
                            .text_size(px(11.))
                            .text_color(t.warn())
                            .child("Enter positive width, thickness, fusing time, and ambient < 1084 °C"),
                    })
            }
            CalcTab::PthWavelength => {
                let pth = (|| {
                    solve_pth_hole_size(
                        self.pth_shape,
                        self.pth_level,
                        parse_f64_opt(&self.pth_min_x)?,
                        parse_f64_opt(&self.pth_max_x)?,
                        parse_f64_opt(&self.pth_min_y).unwrap_or(0.0),
                        parse_f64_opt(&self.pth_max_y).unwrap_or(0.0),
                        parse_f64_opt(&self.pth_step)?,
                        self.pth_rounding,
                    )
                })();
                let wl = (|| {
                    solve_wavelength(
                        parse_f64_opt(&self.wl_freq_mhz)?,
                        parse_f64_opt(&self.wl_er)?,
                        parse_f64_opt(&self.wl_ur)?,
                    )
                })();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("IPC-2222B PLATED THROUGH-HOLE (PTH) SIZE"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children([
                                ("Round", PthLeadShape::Round),
                                ("Square", PthLeadShape::Square),
                                ("Rect", PthLeadShape::Rectangular),
                            ].into_iter().map(|(lbl, sh)| {
                                let sel = self.pth_shape == sh;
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
                                        this.pth_shape = sh;
                                        cx.notify();
                                    }))
                            }))
                            .children([
                                ("Level A", PthDensityLevel::A),
                                ("Level B", PthDensityLevel::B),
                                ("Level C", PthDensityLevel::C),
                            ].into_iter().map(|(lbl, lvl)| {
                                let sel = self.pth_level == lvl;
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
                                        this.pth_level = lvl;
                                        cx.notify();
                                    }))
                            }))
                            .children([
                                ("Nearest", PthRounding::Nearest),
                                ("Round Up", PthRounding::Up),
                            ].into_iter().map(|(lbl, rnd)| {
                                let sel = self.pth_rounding == rnd;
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
                                        this.pth_rounding = rnd;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(input_row("pth-minx", FieldId::PthMinX, "Lead min X / dia", &self.pth_min_x, "mm", cx))
                    .child(input_row("pth-maxx", FieldId::PthMaxX, "Lead max X / dia", &self.pth_max_x, "mm", cx))
                    .when(self.pth_shape == PthLeadShape::Rectangular, |d| {
                        d.child(input_row("pth-miny", FieldId::PthMinY, "Lead min Y", &self.pth_min_y, "mm", cx))
                            .child(input_row("pth-maxy", FieldId::PthMaxY, "Lead max Y", &self.pth_max_y, "mm", cx))
                    })
                    .child(input_row("pth-step", FieldId::PthStep, "Drill rounding step", &self.pth_step, "mm", cx))
                    .child(match pth {
                        Some(r) => div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(result_row("Effective lead Ø", format!("{:.3} .. {:.3} mm", r.lead_min_mm, r.lead_max_mm)))
                            .child(result_row("Allowable hole", format!("{:.3} .. {:.3} mm", r.hole_min_mm, r.hole_max_mm)))
                            .child(result_row("Recommended hole", format!("{:.3} mm ({:.1} mil)", r.recommended_hole_mm, r.recommended_hole_mm / MIL_IN_MM)))
                            .child(result_row("Min pad diameter", format!("{:.3} mm ({:.1} mil)", r.recommended_pad_mm, r.recommended_pad_mm / MIL_IN_MM))),
                        None => div()
                            .text_size(px(11.))
                            .text_color(t.warn())
                            .child("Enter positive lead dimensions (max >= min) and non-negative step"),
                    })
                    .child(div().h(px(6.)))
                    .child(div().text_size(px(10.)).text_color(t.faint()).child("WAVELENGTH & DIELECTRIC VELOCITY"))
                    .child(input_row("wl-f", FieldId::WlFreqMhz, "Frequency", &self.wl_freq_mhz, "MHz", cx))
                    .child(input_row("wl-er", FieldId::WlEr, "Permittivity (εr)", &self.wl_er, "", cx))
                    .child(input_row("wl-ur", FieldId::WlUr, "Permeability (μr)", &self.wl_ur, "", cx))
                    .child(match wl {
                        Some(r) => div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(result_row("Period (T)", format!("{:.4} ns", r.period_ns)))
                            .child(result_row("Vacuum λ0", format!("{:.3} mm", r.lambda_vac_mm)))
                            .child(result_row("Medium λg", format!("{:.3} mm", r.lambda_med_mm)))
                            .child(result_row("Quarter-wave λg/4", format!("{:.3} mm", r.quarter_wave_mm)))
                            .child(result_row("Velocity (vp / c)", format!("{:.3e} m/s ({:.3}c)", r.velocity_m_s, r.velocity_factor))),
                        None => div()
                            .text_size(px(11.))
                            .text_color(t.warn())
                            .child("Enter positive frequency, εr, and μr"),
                    })
            }
        };
        self.order = order.into_inner();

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
                    .flex_wrap()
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
                                this.ime_marked_utf16 = 0;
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
    fn input_that_does_not_fit_is_refused_whole() {
        assert_eq!(filter_calc_input(FieldId::TwCurrent, "3.5\r\n"), "3.5");
        assert_eq!(filter_calc_input(FieldId::TwCurrent, "-1.2e+3"), "-1.2e+3");
        assert_eq!(filter_calc_input(FieldId::SmdCode, "01C\r\n"), "01C");
        assert_eq!([filter_calc_input(FieldId::TwCurrent, "0,5"), filter_calc_input(FieldId::SmdCode, "01C!")], ["", ""]);
        // The old value stays, and stays selected.
        let mut edit = TextBox::line("1.0".into());
        for text in ["0,5", "500 mA", "\r", "５"] {
            assert!(!put(&mut edit, FieldId::TwCurrent, None, text) && !put(&mut edit, FieldId::TwCurrent, Some(1..2), text));
            assert_eq!((edit.text.as_str(), edit.selected()), ("1.0", 0..3), "{text:?}");
        }
        assert!(!put(&mut edit, FieldId::TwCurrent, None, ""));
        assert!(put(&mut edit, FieldId::TwCurrent, Some(1..3), "") && edit.text == "1");
        assert!(put(&mut edit, FieldId::TwCurrent, Some(0..1), "0.5") && edit.text == "0.5");
    }
    #[test]
    fn a_paste_is_a_value_in_the_unit_of_the_field_or_nothing() {
        let paste = |unit, t| pasted(FieldId::TwCurrent, unit, t);
        assert_eq!(paste("mm", " 10.5 mm\n").as_deref(), Some("10.5"));
        assert_eq!(paste("mm", "10.5mm").as_deref(), Some("10.5"));
        assert_eq!(paste("A", "1e-3").as_deref(), Some("1e-3"));
        assert_eq!(paste("Ω", "50 \u{2126}").as_deref(), Some("50"));
        assert_eq!([paste("A", "500 mA"), paste("A", "10.5 mm"), paste("Ω", "5 kΩ"), paste("V", "5 mV"), paste("s", "5 ms")], [const { None }; 5]);
        assert_eq!([paste("A", "0,5"), paste("A", "1 000"), paste("A", "abc"), paste("A", "A"), paste("A", "")], [const { None }; 5]);
        // 2000 mHz is 2 Hz.
        assert_eq!([pasted(FieldId::WlFreqMhz, "MHz", "2000 MHz").as_deref(), pasted(FieldId::WlFreqMhz, "MHz", "2000 mHz").as_deref()], [Some("2000"), None]);
        assert_eq!(pasted(FieldId::SmdCode, "", "4R7").as_deref(), Some("4R7"));
    }
    #[test]
    fn tab_goes_around_the_fields_of_a_tab() {
        let order = [(FieldId::RegVref, "V"), (FieldId::RegVout, "V"), (FieldId::AttZout, "Ω")];
        assert_eq!(beside(&order, FieldId::RegVref, false), Some(FieldId::RegVout));
        assert_eq!(beside(&order, FieldId::AttZout, false), Some(FieldId::RegVref));
        assert_eq!(beside(&order, FieldId::RegVref, true), Some(FieldId::AttZout));
        assert_eq!(beside(&order, FieldId::WlEr, false), None);
    }
    #[test]
    fn keys_for_the_window_are_left_to_it() {
        assert!(["a", "c", "x", "v", "z", "y"].iter().all(|k| is_editing_key(k)));
        assert!(["s", "w", "tab", "p", "1"].iter().all(|k| !is_editing_key(k)));
    }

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

    #[test]
    fn color_code_and_smd_resistor_decoders_match_iec60062() {
        // 4-band Yellow-Violet-Red-Gold = 4.7 kOhm ±5%
        let r4 = decode_color_code(
            BandCount::Four,
            ColorBand::Yellow,
            ColorBand::Violet,
            ColorBand::Black,
            ColorBand::Red,
            ColorBand::Gold,
            ColorBand::Brown,
        )
        .unwrap();
        assert!((r4.ohms - 4_700.0).abs() < 1e-9);
        assert_eq!(r4.tolerance_pct, 5.0);
        assert_eq!(r4.tcr_ppm_k, None);

        // 5-band Brown-Black-Black-Red-Brown = 10.0 kOhm ±1%
        let r5 = decode_color_code(
            BandCount::Five,
            ColorBand::Brown,
            ColorBand::Black,
            ColorBand::Black,
            ColorBand::Red,
            ColorBand::Brown,
            ColorBand::Brown,
        )
        .unwrap();
        assert!((r5.ohms - 10_000.0).abs() < 1e-9);
        assert_eq!(r5.tolerance_pct, 1.0);

        // 6-band Brown-Green-Black-Gold-Blue-Orange = 15.0 Ohm ±0.25% 15 ppm/K
        let r6 = decode_color_code(
            BandCount::Six,
            ColorBand::Brown,
            ColorBand::Green,
            ColorBand::Black,
            ColorBand::Gold,
            ColorBand::Blue,
            ColorBand::Orange,
        )
        .unwrap();
        assert!((r6.ohms - 15.0).abs() < 1e-9);
        assert_eq!(r6.tolerance_pct, 0.25);
        assert_eq!(r6.tcr_ppm_k, Some(15));

        // SMD 3-digit, 4-digit, R/K/M, jumper, and EIA-96
        assert!((decode_smd_resistor("472").unwrap().ohms - 4_700.0).abs() < 1e-9);
        assert!((decode_smd_resistor("1001").unwrap().ohms - 1_000.0).abs() < 1e-9);
        assert!((decode_smd_resistor("4R7").unwrap().ohms - 4.7).abs() < 1e-9);
        assert!((decode_smd_resistor("R010").unwrap().ohms - 0.01).abs() < 1e-9);
        assert!((decode_smd_resistor("4K7").unwrap().ohms - 4_700.0).abs() < 1e-9);
        assert!((decode_smd_resistor("000").unwrap().ohms - 0.0).abs() < 1e-9);
        assert!((decode_smd_resistor("01C").unwrap().ohms - 10_000.0).abs() < 1e-9);
        assert!((decode_smd_resistor("68X").unwrap().ohms - 49.9).abs() < 1e-9);
        assert!((decode_smd_resistor("01Y").unwrap().ohms - 1.0).abs() < 1e-9);
        assert!(decode_smd_resistor("99C").is_none());
        assert!(decode_smd_resistor("4R7R").is_none());

        // Ambiguous 01R..96R markings return both EIA-96 (×0.01) and R-decimal readings.
        let r47 = decode_smd_resistor_all("47R");
        assert_eq!(r47.len(), 2);
        assert_eq!(r47[0].format, "EIA-96 (1%)");
        assert!((r47[0].ohms - 3.01).abs() < 1e-9);
        assert_eq!(r47[1].format, "R-decimal");
        assert!((r47[1].ohms - 47.0).abs() < 1e-9);

        let r68 = decode_smd_resistor_all("68R");
        assert_eq!(r68.len(), 2);
        assert!((r68[0].ohms - 4.99).abs() < 1e-9);
        assert!((r68[1].ohms - 68.0).abs() < 1e-9);

        // Single-reading controls
        assert_eq!(decode_smd_resistor_all("4R7").len(), 1);
        assert_eq!(decode_smd_resistor_all("47Y").len(), 1);
        assert_eq!(decode_smd_resistor_all("68Y").len(), 1);
        assert_eq!(decode_smd_resistor_all("68R0").len(), 1);
        assert_eq!(decode_smd_resistor_all("97R").len(), 1);
        assert!((decode_smd_resistor_all("97R")[0].ohms - 97.0).abs() < 1e-9);
    }

    #[test]
    fn board_classes_and_fusing_current_match_kicad() {
        assert_eq!(BOARD_CLASSES.len(), 6);
        assert_eq!(BOARD_CLASSES[0].min_track_mm, 0.80);
        assert_eq!(BOARD_CLASSES[0].via_diam_diff_mm, None);
        assert_eq!(BOARD_CLASSES[5].min_track_mm, 0.12);
        assert_eq!(BOARD_CLASSES[5].via_diam_diff_mm, Some(0.20));

        // KiCad panel_fusing_current.cpp defaults: W=0.1 mm, T=0.035 mm, Ta=25 C, t=0.01 s -> 11.21922 A
        let f = solve_fusing_current(0.1, 0.035, 25.0, 0.01).unwrap();
        assert!((f.fusing_current_a - 11.219_221_9).abs() < 1e-4, "got {}", f.fusing_current_a);
        assert!(!f.long_time_warning);

        // Long fusing time (10 s) triggers KiCad's radiative underestimation warning.
        let slow = solve_fusing_current(0.1, 0.035, 25.0, 10.0).unwrap();
        assert!(slow.long_time_warning);
        assert!(solve_fusing_current(0.1, 0.035, 1100.0, 0.01).is_none());
    }

    #[test]
    fn ipc2222b_pth_size_and_wavelength_match_kicad() {
        // Round lead 0.55..0.65 mm, Level B (+0.20 / +0.70): hole_min=0.85, hole_max=1.25, mid=1.05
        let b = solve_pth_hole_size(
            PthLeadShape::Round,
            PthDensityLevel::B,
            0.55,
            0.65,
            0.0,
            0.0,
            0.05,
            PthRounding::Nearest,
        )
        .unwrap();
        assert!((b.hole_min_mm - 0.85).abs() < 1e-6);
        assert!((b.hole_max_mm - 1.25).abs() < 1e-6);
        assert!((b.recommended_hole_mm - 1.05).abs() < 1e-6);

        // Square 0.64 mm pin (0.025" header): effective diagonal = 0.64 * sqrt(2) = 0.905097 mm
        // Level A (+0.25): hole_min = 1.155097 mm; Level C (+0.15): hole_min = 1.055097 mm
        let sq_a = solve_pth_hole_size(
            PthLeadShape::Square,
            PthDensityLevel::A,
            0.64,
            0.64,
            0.0,
            0.0,
            0.05,
            PthRounding::Up,
        )
        .unwrap();
        assert!((sq_a.lead_max_mm - 0.64_f64.hypot(0.64)).abs() < 1e-5);
        assert!(sq_a.recommended_hole_mm >= sq_a.hole_min_mm);

        // Rectangular 0.4 x 0.8 mm lead: diagonal = hypot(0.4, 0.8) = 0.894427 mm
        let rect_c = solve_pth_hole_size(
            PthLeadShape::Rectangular,
            PthDensityLevel::C,
            0.4,
            0.4,
            0.8,
            0.8,
            0.05,
            PthRounding::Nearest,
        )
        .unwrap();
        assert!((rect_c.lead_max_mm - 0.4_f64.hypot(0.8)).abs() < 1e-5);
        assert!((rect_c.hole_min_mm - (rect_c.lead_max_mm + 0.15)).abs() < 1e-5);
        assert!(solve_pth_hole_size(PthLeadShape::Round, PthDensityLevel::B, 0.7, 0.5, 0.0, 0.0, 0.05, PthRounding::Nearest).is_none());

        // Wavelength at 1000 MHz, er = 4.0, ur = 1.0 -> vf = 0.5, lambda_vac = 299.792458 mm, lambda_med = 149.896229 mm
        let wl = solve_wavelength(1000.0, 4.0, 1.0).unwrap();
        assert!((wl.period_ns - 1.0).abs() < 1e-9);
        assert!((wl.velocity_factor - 0.5).abs() < 1e-9);
        assert!((wl.lambda_vac_mm - 299.792_458).abs() < 1e-6);
        assert!((wl.lambda_med_mm - 149.896_229).abs() < 1e-6);
        assert!((wl.quarter_wave_mm - 37.474_057).abs() < 1e-5);
        assert!(solve_wavelength(0.0, 4.0, 1.0).is_none());
    }
}
