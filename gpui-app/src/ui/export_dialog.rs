//! Save As & Manufacturing/Documentation Export dialog.
//!
//! Covers 100% KiCad 10 format outputs backed by Wing 1's lossless writer & exporters:
//! Gerbers, Excellon drill, BOM, POS/CPL, PDF, SVG, STEP, and SexyRendr 3D capture.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{Icon, UiAction, UiCallback, icon};

/// Supported KiCad 10 export formats (verified in `blood-kicad-cli`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    Gerbers,
    ExcellonDrill,
    BomCsv,
    PositionCpl,
    Ipc2581,
    IpcD356,
    GenCad,
    Pdf,
    Svg,
    Dxf,
    Step3d,
    Vrml,
    Glb,
    Brep,
    Stl,
    Ply,
    Xao,
    Idf,
    Stats,
    Stackup,
    SchNetlist,
    Render3dPng,
}

impl ExportFormat {
    pub fn all() -> &'static [Self] {
        &[
            Self::Gerbers,
            Self::ExcellonDrill,
            Self::BomCsv,
            Self::PositionCpl,
            Self::Ipc2581,
            Self::IpcD356,
            Self::GenCad,
            Self::Pdf,
            Self::Svg,
            Self::Dxf,
            Self::Stats,
            Self::Stackup,
            Self::SchNetlist,
            Self::Step3d,
            Self::Vrml,
            Self::Glb,
            Self::Brep,
            Self::Stl,
            Self::Ply,
            Self::Xao,
            Self::Idf,
            Self::Render3dPng,
        ]
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Gerbers => Icon::Plot,
            Self::ExcellonDrill => Icon::Via,
            Self::BomCsv | Self::Stats => Icon::Bom,
            Self::PositionCpl => Icon::PlaceFootprint,
            Self::Ipc2581 | Self::IpcD356 | Self::GenCad => Icon::Export,
            Self::Pdf => Icon::Print,
            Self::Svg | Self::Dxf => Icon::Image,
            Self::Stackup => Icon::Layers,
            Self::SchNetlist => Icon::Nets,
            Self::Step3d
            | Self::Vrml
            | Self::Glb
            | Self::Brep
            | Self::Stl
            | Self::Ply
            | Self::Xao
            | Self::Idf => Icon::Model3d,
            Self::Render3dPng => Icon::View3d,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Gerbers => "Gerbers (RS-274X)",
            Self::ExcellonDrill => "Excellon Drill (.drl)",
            Self::BomCsv => "Bill of Materials (.csv)",
            Self::PositionCpl => "Component Placement (.pos)",
            Self::Ipc2581 => "IPC-2581 Fabrication (.xml)",
            Self::IpcD356 => "IPC-D-356 Netlist Test (.d356)",
            Self::GenCad => "GenCAD Assembly (.cad)",
            Self::Pdf => "PDF Plot (.pdf)",
            Self::Svg => "SVG Vector (.svg)",
            Self::Dxf => "DXF CAD Drawing (.dxf)",
            Self::Stats => "Board Statistics (.json)",
            Self::Stackup => "Layer Stackup (.csv)",
            Self::SchNetlist => "Schematic Netlist (.net)",
            Self::Step3d => "STEP 3D Model (.step)",
            Self::Vrml => "VRML 3D Model (.wrl)",
            Self::Glb => "glTF Binary 3D (.glb)",
            Self::Brep => "OpenCascade BREP (.brep)",
            Self::Stl => "STL 3D Mesh (.stl)",
            Self::Ply => "PLY 3D Mesh (.ply)",
            Self::Xao => "OpenCascade XAO (.xao)",
            Self::Idf => "IDFv3 Mechanical CAD (.emn)",
            Self::Render3dPng => "3D Render (SexyRendr .png)",
        }
    }

    pub fn cli_subcommand(self) -> &'static str {
        match self {
            Self::Gerbers => "pcb export gerbers",
            Self::ExcellonDrill => "pcb export drill",
            Self::BomCsv => "sch export bom",
            Self::PositionCpl => "pcb export pos",
            Self::Ipc2581 => "pcb export ipc2581",
            Self::IpcD356 => "pcb export ipcd356",
            Self::GenCad => "pcb export gencad",
            Self::Pdf => "export pdf",
            Self::Svg => "export svg",
            Self::Dxf => "export dxf",
            Self::Stats => "pcb export stats",
            Self::Stackup => "pcb export stackup",
            Self::SchNetlist => "sch export netlist",
            Self::Step3d => "pcb export step",
            Self::Vrml => "pcb export vrml",
            Self::Glb => "pcb export glb",
            Self::Brep => "pcb export brep",
            Self::Stl => "pcb export stl",
            Self::Ply => "pcb export ply",
            Self::Xao => "pcb export xao",
            Self::Idf => "pcb export idf",
            Self::Render3dPng => "pcb render",
        }
    }

    pub fn default_subdir(self) -> &'static str {
        match self {
            Self::Gerbers | Self::ExcellonDrill => "mfg/gerbers",
            Self::BomCsv | Self::PositionCpl => "mfg/assembly",
            Self::Ipc2581 => "mfg/ipc2581",
            Self::IpcD356 => "mfg/test",
            Self::GenCad => "mfg/gencad",
            Self::Pdf | Self::Svg | Self::Dxf | Self::Stats | Self::Stackup => "mfg/docs",
            Self::SchNetlist => "mfg/netlist",
            Self::Step3d
            | Self::Vrml
            | Self::Glb
            | Self::Brep
            | Self::Stl
            | Self::Ply
            | Self::Xao
            | Self::Idf => "mfg/3d",
            Self::Render3dPng => "mfg/renders",
        }
    }
}

/// Modal Export dialog state.
#[derive(Debug, Clone, Default)]
pub struct ExportDialogState {
    pub is_open: bool,
    pub output_dir: String,
    pub last_status: Option<String>,
    pub busy: bool,
}

impl ExportDialogState {
    pub fn open(&mut self, output_dir: impl Into<String>) {
        self.is_open = true;
        let dir = output_dir.into();
        if !dir.is_empty() {
            self.output_dir = dir;
        }
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.last_status = Some(msg.into());
        self.busy = false;
    }
}

/// Render the Export modal overlay when open.
pub fn render_export_dialog(
    state: &ExportDialogState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    if !state.is_open {
        return div();
    }

    let cb_close = on_action.clone();
    let cb_close_btn = on_action.clone();
    let cb_save_as = on_action.clone();

    let mut grid = div()
        .id("export-dialog-scroll")
        .flex()
        .flex_col()
        .max_h(px(420.0))
        .overflow_y_scroll()
        .gap_1()
        .p_3();
    for &fmt in ExportFormat::all() {
        let cb = on_action.clone();
        grid = grid.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px_2()
                .py(px(5.0))
                .bg(theme.raise())
                .border_1()
                .border_color(theme.line())
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover()).border_color(theme.accent()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::Export(fmt), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(icon(fmt.icon()).size(px(16.0)).text_color(theme.accent()))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(theme.text())
                                        .child(fmt.label()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme.faint())
                                        .child(fmt.default_subdir()),
                                ),
                        ),
                )
                .child(
                    div()
                        .px_2()
                        .py(px(2.0))
                        .bg(theme.panel())
                        .border_1()
                        .border_color(theme.line())
                        .text_size(px(10.0))
                        .text_color(theme.accent())
                        .child("Export"),
                ),
        );
    }

    let out_label = if state.output_dir.is_empty() {
        "Output: project mfg/ directory".to_string()
    } else {
        format!("Output: {}", state.output_dir)
    };

    let mut modal = div()
        .w(px(460.0))
        .flex()
        .flex_col()
        .bg(theme.panel())
        .border_1()
        .border_color(theme.rule())
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px_3()
                .py_2()
                .bg(theme.raise())
                .border_b_1()
                .border_color(theme.line())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.0))
                        .text_color(theme.text())
                        .child(icon(Icon::Export).size(px(14.0)).text_color(theme.accent()))
                        .child("Export / Save As (KiCad 10 Lossless)"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py(px(2.0))
                                .bg(theme.bg())
                                .border_1()
                                .border_color(theme.line())
                                .cursor_pointer()
                                .text_size(px(10.0))
                                .text_color(theme.text())
                                .hover(|s| s.bg(theme.hover()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_save_as(UiAction::SaveAs, window, cx);
                                })
                                .child(icon(Icon::SaveAs).size(px(12.0)).text_color(theme.dim()))
                                .child("Save As..."),
                        )
                        .child(
                            div()
                                .cursor_pointer()
                                .p(px(3.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme.hover()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close_btn(UiAction::CloseExportDialog, window, cx);
                                })
                                .child(icon(Icon::Close).size(px(12.0)).text_color(theme.dim())),
                        ),
                ),
        )
        .child(
            div()
                .px_3()
                .py_1()
                .bg(theme.bg())
                .border_b_1()
                .border_color(theme.line())
                .text_size(px(10.0))
                .text_color(theme.dim())
                .child(SharedString::from(out_label)),
        )
        .child(grid);

    if let Some(status) = &state.last_status {
        modal = modal.child(
            div()
                .px_3()
                .py_2()
                .bg(theme.bg())
                .border_t_1()
                .border_color(theme.line())
                .text_size(px(11.0))
                .text_color(theme.ok())
                .child(SharedString::from(status.clone())),
        );
    }

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.overlay_backdrop())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cb_close(UiAction::CloseExportDialog, window, cx);
        })
        .child(modal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_formats_cover_full_kicad10_outputs() {
        let all = ExportFormat::all();
        assert_eq!(all.len(), 22);
        assert_eq!(ExportFormat::Gerbers.default_subdir(), "mfg/gerbers");
        assert_eq!(ExportFormat::Step3d.cli_subcommand(), "pcb export step");
        assert_eq!(ExportFormat::Ipc2581.cli_subcommand(), "pcb export ipc2581");
        assert_eq!(ExportFormat::IpcD356.cli_subcommand(), "pcb export ipcd356");
        assert_eq!(ExportFormat::GenCad.cli_subcommand(), "pcb export gencad");
        assert_eq!(ExportFormat::Dxf.cli_subcommand(), "export dxf");
        assert_eq!(ExportFormat::Stats.cli_subcommand(), "pcb export stats");
        assert_eq!(ExportFormat::Stackup.cli_subcommand(), "pcb export stackup");
        assert_eq!(ExportFormat::SchNetlist.cli_subcommand(), "sch export netlist");
        assert_eq!(ExportFormat::Vrml.cli_subcommand(), "pcb export vrml");
        assert_eq!(ExportFormat::Glb.cli_subcommand(), "pcb export glb");
        assert_eq!(ExportFormat::Brep.cli_subcommand(), "pcb export brep");
        assert_eq!(ExportFormat::Stl.cli_subcommand(), "pcb export stl");
        assert_eq!(ExportFormat::Ply.cli_subcommand(), "pcb export ply");
        assert_eq!(ExportFormat::Xao.cli_subcommand(), "pcb export xao");
        assert_eq!(ExportFormat::Idf.cli_subcommand(), "pcb export idf");
    }
}
