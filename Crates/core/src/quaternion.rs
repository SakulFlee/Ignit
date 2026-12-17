use cgmath::{Matrix3, Quaternion};

/// Extracts `(pitch, yaw)` in radians from a camera rotation quaternion.
pub fn quaternion_to_pitch_yaw(q: &Quaternion<f32>) -> (f32, f32) {
    let yaw = f32::atan2(
        2.0 * (q.v.y * q.v.z + q.s * q.v.x),
        q.s * q.s - q.v.x * q.v.x - q.v.y * q.v.y + q.v.z * q.v.z,
    );
    let pitch = f32::asin(-2.0 * (q.v.x * q.v.z - q.s * q.v.y));

    (pitch, yaw)
}

/// Extracts the yaw (about Y), pitch (about Z), and roll (about X) angles that
/// reconstruct `q` as `q_yaw * q_pitch * q_roll`.
///
/// This is the inverse of the camera rotation convention used when spawning
/// `CameraDescriptor`s. At ±90° pitch the yaw/roll split is not unique; the
/// returned angles still reconstruct the same rotation.
pub fn quaternion_to_yaw_pitch_roll(q: &Quaternion<f32>) -> (f32, f32, f32) {
    let m = Matrix3::from(*q);

    // cgmath matrices are indexed as m[column][row].
    let pitch = m[0][1].clamp(-1.0, 1.0).asin();
    let roll = (-m[2][1]).atan2(m[1][1]);
    let yaw = (-m[0][2]).atan2(m[0][0]);

    (yaw, pitch, roll)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{InnerSpace, Rad, Rotation3, Vector3};

    fn rotation(yaw: f32, pitch: f32, roll: f32) -> Quaternion<f32> {
        let q_yaw = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(yaw));
        let q_pitch = Quaternion::from_axis_angle(Vector3::unit_z(), Rad(pitch));
        let q_roll = Quaternion::from_axis_angle(Vector3::unit_x(), Rad(roll));
        (q_yaw * q_pitch * q_roll).normalize()
    }

    #[test]
    fn yaw_pitch_roll_round_trip_reconstructs_the_rotation() {
        let cases: [(f32, f32, f32); 6] = [
            (0.0, 0.0, 0.0),
            (90.0, 0.0, 0.0),
            (0.0, 90.0, 0.0),
            (0.0, 0.0, 90.0),
            (37.0, -22.0, 11.0),
            (-140.0, 35.0, -60.0),
        ];

        for (yaw_deg, pitch_deg, roll_deg) in cases {
            let original = rotation(
                yaw_deg.to_radians(),
                pitch_deg.to_radians(),
                roll_deg.to_radians(),
            );
            let (yaw, pitch, roll) = quaternion_to_yaw_pitch_roll(&original);
            let rebuilt = rotation(yaw, pitch, roll);

            // Quaternions are a double cover, so compare how both rotate a
            // probe vector rather than the raw components.
            let probe = Vector3::new(0.3, -0.7, 1.1);
            let expected = original * probe;
            let actual = rebuilt * probe;
            assert!((actual.x - expected.x).abs() < 1e-5, "{actual:?}");
            assert!((actual.y - expected.y).abs() < 1e-5, "{actual:?}");
            assert!((actual.z - expected.z).abs() < 1e-5, "{actual:?}");
        }
    }
}
