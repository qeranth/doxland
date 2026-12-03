const ACTIONABLE = 'button, summary, a[href], input, label';

export function onFirstUse(root: HTMLElement, load: () => Promise<void>, signal: AbortSignal): void {
    let ready = false;
    let loading: Promise<void> | null = null;
    const start = (): Promise<void> => {
        loading ??= load().then(() => {
            ready = true;
        });
        return loading;
    };
    const warm = (): void => {
        void start().catch(() => undefined);
    };
    root.addEventListener('pointerdown', warm, { passive: true, signal });
    root.addEventListener('focusin', warm, { signal });
    root.addEventListener('keydown', warm, { signal });
    root.addEventListener(
        'click',
        (event) => {
            if (ready) {
                return;
            }
            if (event.defaultPrevented) {
                warm();
                return;
            }
            const target = event.target instanceof Element ? event.target.closest(ACTIONABLE) : null;
            if (!(target instanceof HTMLElement) || !root.contains(target)) {
                return;
            }
            event.preventDefault();
            event.stopImmediatePropagation();
            void start().then(
                () => {
                    if (!signal.aborted && target.isConnected) {
                        target.click();
                    }
                },
                () => undefined,
            );
        },
        { capture: true, signal },
    );
}
