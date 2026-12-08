//! Cutting a repeating texture span into pieces inside one copy of the
//! texture (the engine's `cut` in host-render.cpp): wgpu samples without
//! GL_REPEAT, so a plane's single repeating quad becomes one quad per copy.

/// A piece: position from/to, texel from/to (within one copy).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub p0: f32,
    pub p1: f32,
    pub t0: f32,
    pub t1: f32,
}

/// Cuts the texel interval `[t0, t1]`, mapped onto positions `[p0, p1]`, at
/// multiples of `size`.
pub fn cut(p0: f32, p1: f32, t0: f32, t1: f32, size: f32, repeat: bool) -> Vec<Piece> {
    if !repeat || size <= 0.0 || t1 == t0 {
        return vec![Piece { p0, p1, t0, t1 }];
    }
    let backwards = t1 < t0;
    let (lo, hi) = if backwards { (t1, t0) } else { (t0, t1) };
    let mut out = Vec::new();
    let mut k = (lo / size).floor();
    while k * size < hi {
        let a = lo.max(k * size);
        let b = hi.min((k + 1.0) * size);
        if b > a {
            let fa = (a - t0) / (t1 - t0);
            let fb = (b - t0) / (t1 - t0);
            let (ta, tb) = (a - k * size, b - k * size);
            out.push(if backwards {
                Piece {
                    p0: p0 + fb * (p1 - p0),
                    p1: p0 + fa * (p1 - p0),
                    t0: tb,
                    t1: ta,
                }
            } else {
                Piece {
                    p0: p0 + fa * (p1 - p0),
                    p1: p0 + fb * (p1 - p0),
                    t0: ta,
                    t1: tb,
                }
            });
        }
        k += 1.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_over_two_copies_is_two_pieces() {
        let pieces = cut(0.0, 100.0, 30.0, 130.0, 64.0, true);
        assert_eq!(pieces.len(), 3);
        assert_eq!(
            pieces[0],
            Piece {
                p0: 0.0,
                p1: 34.0,
                t0: 30.0,
                t1: 64.0
            }
        );
        assert_eq!(
            pieces[1],
            Piece {
                p0: 34.0,
                p1: 98.0,
                t0: 0.0,
                t1: 64.0
            }
        );
        assert_eq!(
            pieces[2],
            Piece {
                p0: 98.0,
                p1: 100.0,
                t0: 0.0,
                t1: 2.0
            }
        );
    }

    #[test]
    fn without_repeat_the_span_stays_whole() {
        assert_eq!(cut(0.0, 10.0, 0.0, 99.0, 64.0, false).len(), 1);
    }
}
