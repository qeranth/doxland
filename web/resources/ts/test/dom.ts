export function mount(markup: string): void {
    const parsed = new DOMParser().parseFromString(`<!doctype html><html><body>${markup}</body></html>`, 'text/html');
    document.body.replaceChildren(...Array.from(parsed.body.childNodes, (node) => document.importNode(node, true)));
}

export function setHash(hash: string): void {
    history.replaceState(null, '', `${location.pathname}${hash}`);
}

export function need<T extends Element>(selector: string, kind: abstract new () => T): T {
    const node = document.querySelector(selector);
    if (!(node instanceof kind)) {
        throw new Error(`missing ${selector}`);
    }
    return node;
}

export function click(node: Element, init: MouseEventInit = {}): MouseEvent {
    const event = new MouseEvent('click', { bubbles: true, cancelable: true, button: 0, ...init });
    node.dispatchEvent(event);
    return event;
}

function nextTask(): Promise<void> {
    return new Promise((resolve) => {
        setTimeout(resolve, 0);
    });
}

export async function flush(): Promise<void> {
    await nextTask();
    await nextTask();
}
