//! Angles and view geometry (Source conventions: yaw counter-clockwise from +X, pitch positive = down).

use crate::demo::model::Vec3;

pub const EYE_STAND: f32 = 64.0;
pub const EYE_CROUCH: f32 = 46.0;
/// Head centre is a little below the eye origin.
pub const HEAD_DROP: f32 = 2.0;

/// Shortest signed difference a - b in degrees, in (-180, 180].
pub fn angle_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d <= -180.0 {
        d += 360.0;
    }
    d
}

/// Eye height for a duck amount in 0..=1.
pub fn eye_height(duck: f32) -> f32 {
    EYE_STAND + (EYE_CROUCH - EYE_STAND) * duck.clamp(0.0, 1.0)
}

/// (yaw, pitch) that looks from `from` to `to`.
pub fn look_at(from: Vec3, to: Vec3) -> (f32, f32) {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dz = to.z - from.z;
    let yaw = dy.atan2(dx).to_degrees();
    let horiz = (dx * dx + dy * dy).sqrt();
    let pitch = -(dz.atan2(horiz)).to_degrees();
    (yaw, pitch)
}

/// Unit view vector.
pub fn view_dir(yaw: f32, pitch: f32) -> Vec3 {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    Vec3::new(p.cos() * y.cos(), p.cos() * y.sin(), -p.sin())
}

/// Total angle between a view and the direction to a target, degrees.
pub fn angle_to(yaw: f32, pitch: f32, from: Vec3, to: Vec3) -> f32 {
    let v = view_dir(yaw, pitch);
    let d = Vec3::new(to.x - from.x, to.y - from.y, to.z - from.z);
    let len = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
    if len < 1e-3 {
        return 0.0;
    }
    let dot = ((v.x * d.x + v.y * d.y + v.z * d.z) / len).clamp(-1.0, 1.0);
    dot.acos().to_degrees()
}

/// Component errors (yaw, pitch) of a view relative to the direction to `to`; signed, degrees.
pub fn aim_error(yaw: f32, pitch: f32, from: Vec3, to: Vec3) -> (f32, f32) {
    let (ty, tp) = look_at(from, to);
    (angle_diff(yaw, ty), pitch - tp)
}

/// Lateral speed (positive = to the right of the view) and forward speed.
pub fn local_velocity(yaw: f32, vx: f32, vy: f32) -> (f32, f32) {
    let y = yaw.to_radians();
    let fwd = vx * y.cos() + vy * y.sin();
    let right = vx * y.sin() - vy * y.cos();
    (right, fwd)
}

pub fn median(v: &mut [f32]) -> Option<f32> {
    let mut w: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if w.is_empty() {
        return None;
    }
    w.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = w.len();
    Some(if n % 2 == 1 { w[n / 2] } else { (w[n / 2 - 1] + w[n / 2]) / 2.0 })
}

pub fn mean(v: &[f32]) -> Option<f32> {
    let w: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if w.is_empty() { None } else { Some(w.iter().sum::<f32>() / w.len() as f32) }
}

pub fn pct(part: usize, total: usize) -> f32 {
    if total == 0 { 0.0 } else { part as f32 * 100.0 / total as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_wraps() {
        assert!((angle_diff(179.0, -179.0) - (-2.0)).abs() < 1e-4);
        assert!((angle_diff(-179.0, 179.0) - 2.0).abs() < 1e-4);
        assert!((angle_diff(10.0, 350.0) - 20.0).abs() < 1e-4);
    }

    #[test]
    fn look_at_axes() {
        let o = Vec3::new(0.0, 0.0, 0.0);
        let (y, p) = look_at(o, Vec3::new(0.0, 100.0, 0.0));
        assert!((y - 90.0).abs() < 1e-3 && p.abs() < 1e-3);
        let (_, p) = look_at(o, Vec3::new(100.0, 0.0, -100.0));
        assert!((p - 45.0).abs() < 1e-3, "looking down is positive pitch");
        assert!(angle_to(0.0, 0.0, o, Vec3::new(100.0, 100.0, 0.0)) - 45.0 < 1e-3);
    }

    #[test]
    fn local_velocity_right() {
        // facing +X, moving -Y is moving to the right
        let (r, f) = local_velocity(0.0, 0.0, -200.0);
        assert!((r - 200.0).abs() < 1e-3 && f.abs() < 1e-3);
    }
}
