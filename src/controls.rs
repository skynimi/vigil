use eframe::egui::*;

#[derive(Clone, Copy)]
pub enum Icon {
    Camera,
    Pause,
    Resume,
    Detect,
    Track,
    Photo,
    Record,
    More,
    Settings,
    Expand,
    Folder,
    Refresh,
    Close,
    Chart,
    Stop,
}
impl Icon {
    fn draw(self, p: &Painter, c: Pos2, ink: Color32, active: bool) {
        let s = Stroke::new(1.7_f32, ink);
        let at = |x, y| c + vec2(x, y);
        let path = |a: &[(f32, f32)]| {
            p.add(Shape::line(a.iter().map(|&(x, y)| at(x, y)).collect(), s));
        };
        let ring = |r| {
            p.circle_stroke(c, r, s);
        };
        let outline = |w, h, r| {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(w, h)),
                r,
                s,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Camera => {
                p.rect_stroke(
                    Rect::from_min_max(at(-10., -7.), at(4., 7.)),
                    3,
                    s,
                    StrokeKind::Middle,
                );
                path(&[(4., -2.), (10., -6.), (10., 6.), (4., 2.)]);
            }
            Self::Stop => {
                p.rect_filled(Rect::from_center_size(c, Vec2::splat(15.)), 4, ink);
            }
            Self::Pause => {
                for i in [-4., 4.] {
                    p.rect_filled(Rect::from_center_size(at(i, 0.), vec2(3., 16.)), 2, ink);
                }
            }
            Self::Resume => {
                p.add(Shape::convex_polygon(
                    vec![at(-6., -8.), at(8., 0.), at(-6., 8.)],
                    ink,
                    Stroke::NONE,
                ));
            }
            Self::Detect | Self::Expand => {
                for x in [-1., 1.] {
                    for y in [-1., 1.] {
                        path(&[
                            (x * 4., y * 9.),
                            (x * 8., y * 9.),
                            (x * 9., y * 8.),
                            (x * 9., y * 4.),
                        ]);
                    }
                }
                if matches!(self, Self::Detect) {
                    ring(4.);
                }
            }
            Self::Track => {
                ring(7.);
                for i in [-1., 1.] {
                    path(&[(0., 6. * i), (0., 11. * i)]);
                    path(&[(6. * i, 0.), (11. * i, 0.)]);
                }
                p.circle_filled(c, 2., ink);
            }
            Self::Photo => {
                outline(20., 14., 3);
                ring(4.);
                path(&[(-5., -7.), (-3., -10.), (3., -10.), (5., -7.)]);
            }
            Self::Record => {
                ring(12.);
                let red = Color32::from_rgb(255, 59, 48);
                if active {
                    p.rect_filled(Rect::from_center_size(c, Vec2::splat(12.)), 3, red);
                } else {
                    p.circle_filled(c, 8.5, red);
                }
            }
            Self::More => {
                for i in [-6., 0., 6.] {
                    p.circle_filled(at(i, 0.), 1.7, ink);
                }
            }
            Self::Settings => {
                for (x, y) in [(-4., -6.), (4., 0.), (-2., 6.)] {
                    path(&[(-10., y), (x - 2., y)]);
                    p.circle_stroke(at(x, y), 2., s);
                    path(&[(x + 2., y), (10., y)]);
                }
            }
            Self::Folder => path(&[
                (-10., 7.),
                (-10., -8.),
                (-3., -8.),
                (0., -5.),
                (10., -5.),
                (10., 7.),
                (-10., 7.),
            ]),
            Self::Refresh => {
                p.add(Shape::line(
                    (0..28)
                        .map(|i| {
                            let a = i as f32 * 0.2;
                            at(a.cos() * 8., a.sin() * 8.)
                        })
                        .collect(),
                    s,
                ));
                path(&[(1., -6.), (7., -5.), (7., -11.)]);
            }
            Self::Close => {
                path(&[(-6., -6.), (6., 6.)]);
                path(&[(-6., 6.), (6., -6.)]);
            }
            Self::Chart => {
                for (x, y) in [(-6., 1.), (0., -7.), (6., -3.)] {
                    path(&[(x, y), (x, 7.)]);
                }
            }
        }
    }
}
pub fn tool(ui: &mut Ui, icon: Icon, title: &str, on: bool, enabled: bool) -> bool {
    let (r, res) = ui.allocate_exact_size(
        Vec2::splat(36.),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let res = res.on_hover_text(title);
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, on, title));
    let hover = ui
        .ctx()
        .animate_bool(res.id.with("hover"), enabled && res.hovered());
    let press = ui.ctx().animate_bool_with_time(
        res.id.with("press"),
        res.is_pointer_button_down_on(),
        ui.style().animation_time.min(0.09),
    );
    let v = ui.visuals();
    let ink = v.text_color();
    let active = on && !matches!(icon, Icon::Record);
    let fg = if active { v.hyperlink_color } else { ink };
    ui.painter().circle_filled(
        r.center(),
        18. - press * 2.,
        fg.gamma_multiply(if active {
            0.16 + hover * 0.09
        } else {
            hover * 0.1 + press * 0.08
        }),
    );
    if res.has_focus() {
        ui.painter()
            .circle_stroke(r.center(), 17., v.selection.stroke);
    }
    icon.draw(
        ui.painter(),
        r.center() + vec2(0., press),
        if enabled {
            fg
        } else {
            ink.gamma_multiply(0.35)
        },
        on,
    );
    if enabled && res.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    enabled && res.clicked()
}
pub fn switch(ui: &mut Ui, label: &str, value: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (r, response) = ui.allocate_exact_size(vec2(36., 22.), Sense::click());
            if response.clicked() {
                *value = !*value;
            }
            response
                .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *value, label));
            let t = ui.ctx().animate_bool(response.id, *value);
            let bg = if *value {
                ui.visuals().hyperlink_color
            } else {
                Color32::from_gray(129)
            };
            ui.painter().rect_filled(r, 11, bg);
            ui.painter().circle_filled(
                pos2(r.left() + 11. + 14. * t, r.center().y),
                9.,
                Color32::WHITE,
            );
            if response.has_focus() {
                ui.painter().rect_stroke(
                    r.expand(2.),
                    13,
                    ui.visuals().selection.stroke,
                    StrokeKind::Outside,
                );
            }
        });
    });
}
