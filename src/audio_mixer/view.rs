use super::{Action, AppVolume, Snapshot};
use crate::{
    icons, paint,
    theme::{self, W},
};
use eframe::egui::{self, Align, Align2, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::path::Path;

const ACCENT: Color32 = Color32::from_rgb(128, 223, 185);
const ROW_H: f32 = 32.0;

#[derive(Default)]
pub(super) struct MixerView {
    pub(super) choosing: bool,
    icons: icons::Cache,
}
impl MixerView {
    pub fn back(&mut self) -> bool {
        std::mem::take(&mut self.choosing)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        data: &Snapshot,
        loaded: bool,
        error: &str,
    ) -> ((egui::Id, f32), Option<Action>) {
        let mut action = None;
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 3.0);
        let output = data.outputs.iter().find(|d| d.default);
        let name = output.map(|d| d.name.as_str()).unwrap_or(if loaded {
            "未设置默认设备"
        } else {
            "正在读取设备…"
        });
        let (bar, toggle) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
        toggle.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!("切换播放设备，{name}"),
            )
        });
        let hover =
            ui.ctx()
                .animate_bool_with_time(toggle.id.with("hover"), toggle.hovered(), 0.12);
        ui.painter()
            .rect_filled(bar, 8, Color32::from_gray((31.0 + hover * 9.0) as u8));
        let c = paint::Card::new(ui, Pos2::ZERO, ui.clip_rect());
        let center = bar.left_center() + egui::vec2(21.0, 0.0);
        c.circle(center.x, center.y, 12.5, Color32::from_rgb(34, 64, 54));
        paint::speaker(&c, center.x, center.y, false, ACCENT);
        ui.painter().text(
            bar.left_top() + egui::vec2(43., 5.),
            Align2::LEFT_TOP,
            "播放设备",
            theme::font(10., W::Regular),
            theme::GRAY,
        );
        let display_name = device_label(name);
        let truncated = line(
            ui,
            egui::pos2(bar.left() + 43., bar.top() + 27.5),
            bar.width() - 77.,
            &display_name,
            14.,
            W::Semibold,
            theme::WHITE,
        );
        let rotation =
            ui.ctx()
                .animate_bool_with_time(toggle.id.with("arrow"), self.choosing, 0.16);
        let arrow = bar.right_center() - egui::vec2(15., 0.);
        let tilt = 1.0 - 2.0 * rotation;
        ui.painter().add(egui::Shape::line(
            vec![
                arrow + egui::vec2(-4., -1.8 * tilt),
                arrow + egui::vec2(0., 1.8 * tilt),
                arrow + egui::vec2(4., -1.8 * tilt),
            ],
            Stroke::new(1.5, theme::GRAY),
        ));
        let toggle = if truncated {
            toggle.on_hover_text(name)
        } else {
            toggle
        };
        if toggle.clicked() {
            self.choosing = !self.choosing;
        }
        let (section, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 19.), Sense::hover());
        let heading = if self.choosing {
            "选择输出设备"
        } else {
            "应用音量"
        };
        ui.painter().text(
            section.left_center() + egui::vec2(2., 0.),
            Align2::LEFT_CENTER,
            heading,
            theme::font(11., W::Semibold),
            theme::GRAY,
        );
        let refresh = Rect::from_center_size(
            section.right_center() - egui::vec2(13., 0.),
            egui::vec2(24., 20.),
        );
        let hit = ui.interact(refresh, ui.id().with("refresh"), Sense::click());
        let ink = if hit.hovered() {
            theme::WHITE
        } else {
            theme::DIM
        };
        let p = refresh.center();
        let c = paint::Card::new(ui, Pos2::ZERO, ui.clip_rect());
        c.arc(p.x, p.y, 4.5, -0.45, 4.55, 1.2, ink);
        c.poly(
            &[
                (p.x - 2.8, p.y - 5.8),
                (p.x + 1.5, p.y - 4.5),
                (p.x - 1.8, p.y - 1.8),
            ],
            ink,
        );
        hit.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "刷新声音设备")
        });
        if hit.on_hover_text("刷新声音设备").clicked() {
            action = Some(Action::Refresh);
        }
        if !error.is_empty() {
            ui.colored_label(theme::RED_TOP, error);
        }
        ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
        ui.spacing_mut().scroll.bar_width = 3.;
        ui.spacing_mut().scroll.floating_allocated_width = 5.;
        ui.spacing_mut().item_spacing.y = 0.;
        let choosing = self.choosing;
        let scroll = egui::ScrollArea::vertical()
            .id_salt(("mixer-list", choosing))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if choosing {
                    if data.outputs.is_empty() && loaded {
                        ui.weak("暂无可用播放设备");
                    }
                    for dev in &data.outputs {
                        ui.push_id(&dev.id, |ui| {
                            let (r, hit) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            hit.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::RadioButton,
                                    true,
                                    dev.default,
                                    &dev.name,
                                )
                            });
                            let hover = ui.ctx().animate_bool_with_time(
                                hit.id.with("hover"),
                                hit.hovered(),
                                0.10,
                            );
                            if hover > 0.0 {
                                ui.painter().rect_filled(
                                    r.shrink2(egui::vec2(0., 1.)),
                                    5,
                                    Color32::from_white_alpha((18. * hover) as u8),
                                );
                            }
                            let truncated = line(
                                ui,
                                r.left_center() + egui::vec2(8., 0.),
                                r.width() - 39.,
                                &device_label(&dev.name),
                                13.,
                                W::Regular,
                                if dev.default { ACCENT } else { theme::WHITE },
                            );
                            if dev.default {
                                let c = paint::Card::new(ui, Pos2::ZERO, ui.clip_rect());
                                paint::check(
                                    &c,
                                    r.right() - 15.,
                                    r.center().y,
                                    12.,
                                    1.,
                                    1.7,
                                    ACCENT,
                                );
                            }
                            divider(ui, r);
                            let hit = if truncated {
                                hit.on_hover_text(&dev.name)
                            } else {
                                hit
                            };
                            if hit.clicked() {
                                self.choosing = false;
                                if !dev.default {
                                    action = Some(Action::Output(dev.id.clone()));
                                }
                            }
                        });
                    }
                } else {
                    if data.apps.is_empty() {
                        ui.weak(if loaded {
                            "暂无使用声音的应用"
                        } else {
                            "正在读取应用…"
                        });
                    }
                    for app in &data.apps {
                        if let Some(a) = ui
                            .push_id(&app.group, |ui| app_row(ui, app, &mut self.icons))
                            .inner
                        {
                            action = Some(a);
                        }
                    }
                }
            });
        ((scroll.id, scroll.state.offset.y), action)
    }
}

fn device_label(name: &str) -> String {
    if let Some((role, model)) = name
        .split_once(" (")
        .and_then(|(role, tail)| tail.strip_suffix(')').map(|model| (role, model)))
    {
        format!("{role} · {model}")
    } else {
        name.to_owned()
    }
}
fn line(
    ui: &egui::Ui,
    at: Pos2,
    width: f32,
    text: &str,
    size: f32,
    weight: W,
    color: Color32,
) -> bool {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.into(), theme::font(size, weight), color);
    job.wrap.max_rows = 1;
    job.wrap.max_width = width.max(1.0);
    job.wrap.break_anywhere = true;
    let galley = ui.fonts(|f| f.layout_job(job));
    let truncated = galley.elided;
    ui.painter()
        .galley(at - egui::vec2(0., galley.size().y / 2.), galley, color);
    truncated
}
fn divider(ui: &egui::Ui, row: Rect) {
    ui.painter().hline(
        row.left() + 2.0..=row.right() - 2.0,
        row.bottom() - 0.5,
        Stroke::new(0.6, Color32::from_gray(34)),
    );
}
fn app_row(ui: &mut egui::Ui, app: &AppVolume, icons: &mut icons::Cache) -> Option<Action> {
    let width = ui.available_width();
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, ROW_H), Sense::hover());
    if !ui.is_rect_visible(r) {
        return None;
    }
    let mut action = None;
    let cy = r.center().y;
    let icon = Rect::from_center_size(egui::pos2(r.left() + 13., cy), Vec2::splat(18.));
    let preview = Path::new(&app.group)
        .is_absolute()
        .then(|| icons.get(ui.ctx(), Path::new(&app.group)))
        .flatten()
        .and_then(|p| p.image);
    if let Some(image) = preview {
        ui.painter().image(
            image.id(),
            icon,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        let c = paint::Card::new(ui, Pos2::ZERO, ui.clip_rect());
        if app.group == "system" {
            paint::speaker(&c, icon.center().x, cy, false, theme::GRAY);
        } else {
            paint::note(&c, icon.center().x, cy, 13., theme::GRAY);
        }
    }
    let name = match app.name.to_ascii_lowercase().as_str() {
        "cloudmusic" => "网易云音乐",
        "qqmusic" => "QQ 音乐",
        _ => &app.name,
    };
    let x = r.left() + 29.;
    let thumb = Rect::from_center_size(egui::pos2(r.right() - 12., cy), egui::vec2(24., 26.));
    let level_box =
        Rect::from_center_size(egui::pos2(thumb.left() - 23., cy), egui::vec2(42., 24.));
    let track_w = (width * 0.31).clamp(48., 124.);
    let rail = Rect::from_center_size(
        egui::pos2(level_box.left() - 4. - track_w / 2., cy),
        egui::vec2(track_w, 22.),
    );
    let truncated = line(
        ui,
        egui::pos2(x, cy),
        rail.left() - x - 7.,
        name,
        12.5,
        W::Semibold,
        if app.muted { theme::GRAY } else { theme::WHITE },
    );
    if truncated {
        ui.interact(
            Rect::from_min_max(
                egui::pos2(x, r.top()),
                egui::pos2(rail.left() - 4., r.bottom()),
            ),
            ui.id().with("name"),
            Sense::hover(),
        )
        .on_hover_text(&app.name);
    }
    let key = ui.id().with("pending-volume");
    let now = ui.input(|i| i.time);
    let pending = ui.data(|m| m.get_temp::<(u32, f64)>(key));
    let mut volume = pending
        .filter(|(v, until)| *v != app.volume && *until > now)
        .map_or(app.volume, |(v, _)| v);
    let mut rail_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("volume")
            .max_rect(rail)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    rail_ui.spacing_mut().slider_width = track_w;
    rail_ui.spacing_mut().interact_size.y = 14.0;
    rail_ui.spacing_mut().slider_rail_height = 3.0;
    rail_ui.visuals_mut().selection.bg_fill = if app.muted { theme::DIM } else { ACCENT };
    rail_ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_gray(58);
    rail_ui.visuals_mut().widgets.inactive.fg_stroke.color = Color32::from_gray(235);
    let slider = rail_ui.add(
        egui::Slider::new(&mut volume, 0..=100)
            .show_value(false)
            .trailing_fill(true)
            .smart_aim(false),
    );
    slider.clone().on_hover_text(format!("{name} 音量"));
    let mut number_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("percent")
            .max_rect(level_box)
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::LeftToRight,
            )),
    );
    number_ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    number_ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
    number_ui.visuals_mut().widgets.inactive.fg_stroke.color = theme::GRAY;
    number_ui
        .style_mut()
        .text_styles
        .insert(egui::TextStyle::Button, theme::font(11.5, W::Regular));
    number_ui.spacing_mut().button_padding = Vec2::ZERO;
    let number = number_ui.add(
        egui::DragValue::new(&mut volume)
            .range(0..=100)
            .suffix("%")
            .speed(1.0),
    );
    if slider.changed() || number.changed() {
        ui.data_mut(|m| m.insert_temp(key, (volume, now + 1.0)));
        action = Some(Action::Volume(app.clone(), volume));
    } else if slider.dragged() {
        ui.data_mut(|m| m.insert_temp(key, (volume, now + 1.0)));
    } else if pending.is_some_and(|(v, until)| v == app.volume || until <= now) {
        ui.data_mut(|m| m.remove::<(u32, f64)>(key));
    }
    let mute = ui.interact(thumb, ui.id().with("mute"), Sense::click());
    let label = if app.muted { "取消静音" } else { "静音" };
    mute.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            true,
            app.muted,
            format!("{name} {label}"),
        )
    });
    let c = paint::Card::new(ui, Pos2::ZERO, ui.clip_rect());
    if mute.hovered() {
        ui.painter().rect_filled(thumb, 5, Color32::from_gray(38));
    }
    paint::speaker(
        &c,
        thumb.center().x,
        cy,
        app.muted,
        if app.muted {
            theme::RED_TOP
        } else {
            theme::GRAY
        },
    );
    if mute.on_hover_text(label).clicked() {
        action = Some(Action::Mute(app.clone(), !app.muted));
    }
    divider(ui, r);
    action
}
