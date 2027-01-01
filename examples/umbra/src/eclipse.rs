use edit_film::{
    Frame, Result,
    cairo::{Context, LinearGradient, Operator, RadialGradient},
};
use std::f64::consts::TAU;

fn glow(c: &Context, x: f64, y: f64, r: f64, stops: &[(f64, u32)]) -> Result<()> {
    let g = RadialGradient::new(x, y, 0., x, y, r);
    for &(at, rgba) in stops {
        let channel = |shift: u32| ((rgba >> shift) & 255) as f64 / 255.;
        g.add_color_stop_rgba(at, channel(24), channel(16), channel(8), channel(0));
    }
    c.set_source(&g)?;
    c.rectangle(x - r, y - r, r * 2., r * 2.);
    c.fill()?;
    Ok(())
}

fn corona(c: &Context, t: f64) -> Result<()> {
    let mut seed = 42u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 4294967296.
    };
    glow(
        c,
        -340.,
        -190.,
        1050.,
        &[(0., 0x1f344cff), (1., 0x10183100)],
    )?;
    for _ in 0..1700 {
        let x = random() * 2000. - 1000.;
        let y = random() * 1160. - 580.;
        let size = 0.55 + 2.2 * random().powi(6);
        c.set_source_rgba(0.812, 0.875, 1., 0.14 + 0.62 * random());
        c.rectangle(x + t * size, y, size, size);
        c.fill()?;
    }
    let phase = ((t - 3.7) * 0.29).sin();
    c.save()?;
    c.translate(phase * 35., 1.8 - 16. * phase);
    glow(
        c,
        0.,
        0.,
        920.,
        &[
            (0., 0xffeaadff),
            (0.34, 0xffc266ff),
            (0.39, 0xff9340ba),
            (0.5, 0xf6712c56),
            (0.74, 0xed582022),
            (1., 0xfe602000),
        ],
    )?;
    c.set_operator(Operator::Add);
    c.set_source_rgba(1., 0.675, 0.376, 0.038);
    for _ in 0..3700 {
        let a = random() * TAU;
        let (y, x) = a.sin_cos();
        let reach = 310. + random().powi(3) * (125. + 125. * x * x + 34. * (18. * a + t).sin());
        let (u, v) = (x * reach + y * 12., y * reach - x * 12.);
        c.set_line_width(1. + random() * 3.2);
        c.move_to(x * 278., y * 278.);
        c.curve_to(
            x * 310.,
            y * 310.,
            (652. * x + u) / 3.,
            (652. * y + v) / 3.,
            u,
            v,
        );
        c.stroke()?;
    }
    c.set_operator(Operator::Over);
    glow(
        c,
        0.,
        0.,
        368.,
        &[
            (0., 0xffffeaff),
            (0.79, 0xfffed8ff),
            (0.825, 0xffe7b0ff),
            (0.86, 0xffa74daa),
            (1., 0xfa7a2600),
        ],
    )?;
    c.restore()?;
    let disc = LinearGradient::new(-250., -270., 240., 270.);
    disc.add_color_stop_rgb(0., 0.043, 0.051, 0.09);
    disc.add_color_stop_rgb(1., 0.004, 0.008, 0.035);
    c.set_source(&disc)?;
    c.arc(0., 0., 287., 0., TAU);
    c.fill()?;
    Ok(())
}

fn glare(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    let angle = 2.65 - f.global_ease(2.8, 1.8) * 3.05;
    let flare = (-((f.global_seconds - 3.6) / 0.44).powi(2)).exp();
    let (x, y) = (286. * angle.cos(), 286. * angle.sin());
    let radius = 82. + 165. * flare;
    glow(
        c,
        x,
        y,
        radius * 1.08,
        &[
            (0., 0xa8e4ffdd),
            (0.24, 0x2f9bffc2),
            (0.52, 0x1560eb66),
            (0.78, 0x0c38b824),
            (1., 0x0a2b9900),
        ],
    )?;
    c.set_operator(Operator::Add);
    glow(
        c,
        x,
        y,
        radius * 0.65,
        &[
            (0., 0xffffffff),
            (0.16, 0xc4eeffff),
            (0.45, 0x3aa8ff80),
            (1., 0x1c6cff00),
        ],
    )
}

pub fn draw(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    c.set_source_rgb(0.027, 0.043, 0.086);
    c.paint()?;
    c.save()?;
    c.translate(960., 518.);
    let zoom = 1. + f.global_seconds * 0.014;
    c.scale(zoom, zoom);
    corona(c, f.global_seconds)?;
    glare(f)?;
    c.restore()?;
    Ok(())
}
