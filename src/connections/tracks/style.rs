use super::*;

pub(super) fn draw_gradient_box(
    frame: &mut Frame,
    pos: Point,
    size: maolan_widgets::iced::Size,
    base: Color,
) {
    frame.fill(&Path::rectangle(pos, size), base);
    let top_h = (size.height * 0.45).max(4.0).min(size.height);
    let bottom_h = (size.height * 0.28).max(3.0).min(size.height);
    frame.fill(
        &Path::rectangle(pos, maolan_widgets::iced::Size::new(size.width, top_h)),
        Color::from_rgba(1.0, 1.0, 1.0, 0.05),
    );
    frame.fill(
        &Path::rectangle(
            Point::new(pos.x, pos.y + size.height - bottom_h),
            maolan_widgets::iced::Size::new(size.width, bottom_h),
        ),
        Color::from_rgba(0.0, 0.0, 0.0, 0.08),
    );
}

pub(super) fn draw_true_gradient_box(
    frame: &mut Frame,
    pos: Point,
    size: maolan_widgets::iced::Size,
    base: Color,
) {
    let path = Path::rectangle(pos, size);
    let brighten = |c: Color, amount: f32| Color {
        r: (c.r + amount).min(1.0),
        g: (c.g + amount).min(1.0),
        b: (c.b + amount).min(1.0),
        a: c.a,
    };
    let darken = |c: Color, amount: f32| Color {
        r: (c.r - amount).max(0.0),
        g: (c.g - amount).max(0.0),
        b: (c.b - amount).max(0.0),
        a: c.a,
    };
    let grad = gradient::Linear::new(
        Point::new(pos.x + size.width * 0.5, pos.y),
        Point::new(pos.x + size.width * 0.5, pos.y + size.height),
    )
    .add_stop(0.0, brighten(base, 0.07))
    .add_stop(0.55, base)
    .add_stop(1.0, darken(base, 0.08));
    frame.fill(&path, grad);
}
