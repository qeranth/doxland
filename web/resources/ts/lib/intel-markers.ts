const ANY_MARKER = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u2064\u2066-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff9-\ufffb\u{1d173}-\u{1d17a}\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/u;
export const MARKERS = new RegExp(ANY_MARKER.source, 'gu');
export const PROSE_MARKERS = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b\u200e\u200f\u2028-\u202e\u2060-\u2064\u2066-\u206f\u3164\ufe00-\ufe0d\ufeff\uffa0\ufff9-\ufffb\u{1d173}-\u{1d17a}\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
const SPACE = /\s/u;
const JOINER = /^[\u200c\u200d]$/u;
const SELECTOR = /^[\ufe0e\ufe0f]$/u;
const HEX = /^[0-9A-F]{4,6}$/;

export function isMarker(char: string): boolean {
    return ANY_MARKER.test(char);
}

export function hasMarker(text: string): boolean {
    return ANY_MARKER.test(text);
}

export function markerHex(char: string): string {
    return (char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0');
}

export function markerOfHex(hex: string): string | null {
    if (!HEX.test(hex)) {
        return null;
    }
    const code = Number.parseInt(hex, 16);
    if (code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) {
        return null;
    }
    const char = String.fromCodePoint(code);
    return markerHex(char) === hex && isMarker(char) ? char : null;
}

function visible(char: string | undefined): boolean {
    return char !== undefined && !SPACE.test(char) && !isMarker(char);
}

export function proseKept(chars: readonly string[]): boolean[] {
    let lastVisible = false;
    return chars.map((char, index) => {
        const selector = SELECTOR.test(char);
        const marked = JOINER.test(char) ? !(lastVisible && visible(chars[index + 1])) : selector ? !lastVisible : isMarker(char);
        if (marked) {
            lastVisible = false;
        } else if (!selector) {
            lastVisible = visible(char);
        }
        return !marked;
    });
}
