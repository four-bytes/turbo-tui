//! Terminal text cursor shape and DECSCUSR (`CSI n SP q`) support.
//!
//! In cell mode the terminal draws the cursor, so turbo-tui can only choose its
//! shape and whether it blinks. [`CursorStyle::bytes`] produces the DECSCUSR
//! sequence that selects it; [`DECSCUSR_DEFAULT`] restores the terminal's own
//! setting when the application exits.

/// Terminal text cursor shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    /// Full cell block.
    #[default]
    Block,
    /// Underscore at the bottom of the cell.
    Underline,
    /// Thin vertical bar at the left edge of the cell.
    Bar,
}

impl CursorShape {
    /// DECSCUSR parameter: 1/2 block, 3/4 underline, 5/6 bar; `blink` selects
    /// the odd (blinking) or even (steady) code.
    #[must_use]
    pub const fn decscusr(self, blink: bool) -> u8 {
        let base = match self {
            Self::Block => 1,
            Self::Underline => 3,
            Self::Bar => 5,
        };
        if blink {
            base
        } else {
            base + 1
        }
    }
}

/// A resolved cursor: shape plus blink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorStyle {
    /// Cursor shape.
    pub shape: CursorShape,
    /// Whether the cursor blinks.
    pub blink: bool,
}

impl CursorStyle {
    /// The default cursor style emitted by this crate: a blinking block.
    pub const DEFAULT: Self = Self {
        shape: CursorShape::Block,
        blink: true,
    };

    /// Creates a cursor style from a shape and a blink flag.
    #[must_use]
    pub const fn new(shape: CursorShape, blink: bool) -> Self {
        Self { shape, blink }
    }

    /// Returns this style with a different shape, keeping the blink flag.
    #[must_use]
    pub const fn with_shape(self, shape: CursorShape) -> Self {
        Self {
            shape,
            blink: self.blink,
        }
    }

    /// DECSCUSR parameter for this style.
    #[must_use]
    pub const fn decscusr(self) -> u8 {
        self.shape.decscusr(self.blink)
    }

    /// 5-byte DECSCUSR sequence: `ESC [ <digit> SP q`. All codes are 0..=6.
    #[must_use]
    pub const fn bytes(self) -> [u8; 5] {
        [0x1b, b'[', b'0' + self.decscusr(), b' ', b'q']
    }
}

/// `CSI 0 SP q` — restore the terminal's own cursor setting.
pub const DECSCUSR_DEFAULT: [u8; 5] = [0x1b, b'[', b'0', b' ', b'q'];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decscusr_codes() {
        assert_eq!(CursorShape::Block.decscusr(true), 1);
        assert_eq!(CursorShape::Block.decscusr(false), 2);
        assert_eq!(CursorShape::Underline.decscusr(true), 3);
        assert_eq!(CursorShape::Underline.decscusr(false), 4);
        assert_eq!(CursorShape::Bar.decscusr(true), 5);
        assert_eq!(CursorShape::Bar.decscusr(false), 6);
    }

    #[test]
    fn test_cursor_style_bytes() {
        assert_eq!(
            CursorStyle::new(CursorShape::Bar, true).bytes(),
            *b"\x1b[5 q"
        );
        assert_eq!(CursorStyle::DEFAULT.bytes(), *b"\x1b[1 q");
        assert_eq!(DECSCUSR_DEFAULT, *b"\x1b[0 q");
    }

    #[test]
    fn test_with_shape_keeps_blink() {
        let steady = CursorStyle::new(CursorShape::Block, false);
        assert_eq!(
            steady.with_shape(CursorShape::Underline),
            CursorStyle::new(CursorShape::Underline, false)
        );
    }
}
