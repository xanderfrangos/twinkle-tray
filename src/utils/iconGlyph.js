// Icon glyph rendering without HTML.
//
// Twinkle Tray used to render MDL2/Fluent icons with
//   dangerouslySetInnerHTML={{ __html: `&#x${value};` }}
// which turns any externally influenced value (settings.json, imported config,
// localization) into markup. With nodeIntegration enabled in the settings and
// panel windows that is a code-execution path, so the glyph is produced as a
// plain string instead.
//
// Accepts "E70D", "&#xE70D;", "0xE70D", or an already-decoded glyph.
// Anything that is not a valid code point is rejected, not passed through.

const MAX_CODE_POINT = 0x10FFFF;

export function iconGlyph(value, fallback = "") {
    if (value === null || value === undefined) return fallback;

    const raw = String(value).trim();
    if (!raw) return fallback;

    const hex = raw.match(/^(?:&#[xX]|0[xX])?([0-9a-fA-F]{2,6});?$/);
    if (hex) {
        const code = parseInt(hex[1], 16);
        if (Number.isFinite(code) && code > 0 && code <= MAX_CODE_POINT) {
            return String.fromCodePoint(code);
        }
        return fallback;
    }

    // A single character is already a glyph. Longer text is not an icon and
    // must never reach the DOM as markup.
    return Array.from(raw).length === 1 ? raw : fallback;
}

export default iconGlyph;
