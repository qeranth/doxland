export interface FakeAnimation {
    readonly target: Element;
    readonly keyframes: Keyframe[];
    readonly options: KeyframeAnimationOptions;
    currentTime: number | null;
    startTime: number | null;
    playState: AnimationPlayState;
    readonly finished: Promise<FakeAnimation>;
    cancel(): void;
    finish(): void;
}

export interface AnimationLog {
    readonly made: FakeAnimation[];
    restore(): void;
}

export function fakeAnimations(): AnimationLog {
    const made: FakeAnimation[] = [];
    const real = Element.prototype.animate;
    Element.prototype.animate = function animate(this: Element, keyframes: Keyframe[] | PropertyIndexedKeyframes | null, options?: number | KeyframeAnimationOptions): Animation {
        let resolve: (value: FakeAnimation) => void = () => undefined;
        let reject: (reason: unknown) => void = () => undefined;
        const finished = new Promise<FakeAnimation>((yes, no) => {
            resolve = yes;
            reject = no;
        });
        finished.catch(() => undefined);
        const animation: FakeAnimation = {
            target: this,
            keyframes: Array.isArray(keyframes) ? keyframes : [],
            options: typeof options === 'object' ? options : {},
            currentTime: 0,
            startTime: null,
            playState: 'running',
            finished,
            cancel() {
                if (animation.playState === 'running') {
                    animation.playState = 'idle';
                    reject(new DOMException('cancelled', 'AbortError'));
                }
            },
            finish() {
                if (animation.playState === 'running') {
                    animation.playState = 'finished';
                    const options = animation.options;
                    animation.currentTime = Number(options.duration ?? 0) + Number(options.delay ?? 0);
                    resolve(animation);
                }
            },
        };
        made.push(animation);
        return animation as unknown as Animation;
    };
    return {
        made,
        restore: () => {
            Element.prototype.animate = real;
        },
    };
}

export async function settleAll(log: AnimationLog): Promise<void> {
    for (let round = 0; round < 10; round += 1) {
        const running = log.made.filter((animation) => animation.playState === 'running');
        if (running.length === 0) {
            return;
        }
        for (const animation of running) {
            animation.finish();
        }
        await new Promise((resolve) => setTimeout(resolve, 0));
    }
}

export function instantAnimations(): () => void {
    const real = Element.prototype.animate;
    Element.prototype.animate = function animate(): Animation {
        const finished = Promise.resolve();
        return { finished, currentTime: 0, startTime: null, playState: 'finished', cancel: () => undefined, finish: () => undefined, addEventListener: () => undefined } as unknown as Animation;
    };
    return () => {
        Element.prototype.animate = real;
    };
}
