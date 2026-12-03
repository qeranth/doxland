const SAMPLE = 20_000;
const FAMILY = '"Doxland Mono"';

export function sampleText(text: string | null): string {
    return (text ?? '').slice(0, SAMPLE);
}

export function warmFonts(doc: Document, fragment: DocumentFragment): void {
    const fonts: unknown = Reflect.get(doc, 'fonts');
    if (typeof FontFaceSet !== 'function' || !(fonts instanceof FontFaceSet)) {
        return;
    }
    const regular = sampleText(fragment.textContent);
    const strong = sampleText(Array.from(fragment.querySelectorAll('h1, h2, h3, strong, b, th, .nav-box'), (node) => node.textContent).join(' '));
    for (const [weight, text] of [
        [400, regular],
        [700, strong],
    ] as const) {
        if (text.trim() !== '') {
            fonts.load(`${String(weight)} 1em ${FAMILY}`, text).catch(() => undefined);
        }
    }
}

const LATIN = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789[]()<>-:.,;/|#*_=+!?ğüşıöçĞÜŞİÖÇ';

export function warmFaces(doc: Document): void {
    const fonts: unknown = Reflect.get(doc, 'fonts');
    if (typeof FontFaceSet !== 'function' || !(fonts instanceof FontFaceSet)) {
        return;
    }
    for (const weight of [400, 700]) {
        fonts.load(`${String(weight)} 1em ${FAMILY}`, LATIN).catch(() => undefined);
    }
}
