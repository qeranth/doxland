export type HeadVariant = 'full' | 'compact';

export function headTemplate(doc: Document, variant: HeadVariant): DocumentFragment | null {
    const template = doc.getElementById(`doxland-head-${variant}`);
    return template instanceof HTMLTemplateElement ? template.content : null;
}

export function domVariant(doc: Document): HeadVariant | null {
    const header = doc.querySelector('header.site-head');
    if (header === null) {
        return null;
    }
    return header.classList.contains('full') ? 'full' : 'compact';
}

export function rebuildHeader(doc: Document, variant: HeadVariant): boolean {
    const header = doc.querySelector('header.site-head');
    const navMain = doc.querySelector('header.site-head nav.nav-main');
    const navAcct = doc.querySelector('header.site-head nav.nav-acct');
    const source = headTemplate(doc, variant);
    if (header === null || navMain === null || navAcct === null || source === null) {
        return false;
    }
    const parts = doc.importNode(source, true);
    const slot = parts.querySelector('[data-head-navs]');
    if (variant === 'full') {
        if (slot === null) {
            return false;
        }
        slot.removeAttribute('data-head-navs');
        slot.append(navMain, navAcct);
    } else {
        slot?.remove();
        parts.append(navMain, navAcct);
    }
    header.replaceChildren(parts);
    header.classList.toggle('compact', variant === 'compact');
    header.classList.toggle('full', variant === 'full');
    return true;
}
