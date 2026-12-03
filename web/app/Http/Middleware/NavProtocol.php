<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Clock;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use App\Support\Nav\PrefetchSlots;
use App\Support\PageId;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Http\Response as HttpResponse;
use Illuminate\Routing\Route;
use InvalidArgumentException;
use JsonException;
use Symfony\Component\HttpFoundation\BinaryFileResponse;
use Symfony\Component\HttpFoundation\RedirectResponse;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpFoundation\StreamedResponse;

final readonly class NavProtocol
{
    public const PREFETCH = [
        'home', 'paste.new', 'browse', 'browse.after', 'trending', 'best', 'best.week', 'following', 'following.after',
        'archive*', 'live', 'live.after', 'today', 'today.day', 'days', 'days.after', 'search', 'search.*', 'user.show',
        'user.show.after', 'user.collections*', 'user.friends*', 'collection.show', 'collection.page', 'friends', 'friends.*',
        'ranks', 'contest*', 'contests*', 'docs.*', 'stats', 'verify', 'onion', 'keyboard', 'rules', 'tos',
        'privacy', 'contact', 'language.show',
    ];

    public const NATIVE = [
        'login.store', 'login.2fa.store', 'login.passkey', 'login.2fa.passkey', 'register.store', 'logout',
        'account.reauth.store', 'account.reauth.passkey', 'account.passkeys.store', 'account.passkeys.rename',
        'account.passkeys.passwordless', 'account.passkeys.destroy', 'account.password.update', 'account.destroy', 'language',
        'account.telegram.link', 'account.telegram.widget.store', 'ranks.buy.store',
    ];

    public const MACHINE_POSTS = ['uploads.start', 'uploads.discard', 'paste.vault', 'paste.burn'];

    public const UNWRAPPED_TYPE = 'text/plain; charset=utf-8';

    public function __construct(
        private PrefetchSlots $slots,
        private PageId $page,
        private Metrics $metrics,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $purpose = $this->purpose($request);
        if ($purpose === null) {
            return self::vary($next($request));
        }
        $route = Nav::routeName($request) ?? 'fallback';
        if ($purpose === 'prefetch') {
            if (! self::prefetchable($request)) {
                return $this->refuse('route');
            }
            if (! $this->slots->acquire($request->ip())) {
                return $this->refuse('busy');
            }
            $this->page->start(true);
        }
        $request->attributes->set(Nav::ATTRIBUTE, $purpose);
        $request->headers->set('Accept', 'text/html');
        $started = Clock::now();
        try {
            $response = $next($request);
        } finally {
            $this->slots->release();
        }
        $answer = $this->answer($request, $response, $purpose);
        if (self::label($route) && $answer->getStatusCode() === 200 && $answer->headers->get('Content-Type') === Nav::CONTENT_TYPE) {
            $this->metrics->observe('doxland_web_nav_seconds', ['route' => $route], Clock::now() - $started);
            $this->metrics->observeBytes('doxland_web_nav_bytes', ['route' => $route], mb_strlen((string) $answer->getContent(), '8bit'));
        }

        return $answer;
    }

    public static function refused(): HttpResponse
    {
        return new HttpResponse('', 204, [Nav::REFUSED => 'refused', 'Cache-Control' => 'no-store, private', 'Vary' => Nav::VARY]);
    }

    public static function prefetchable(Request $request): bool
    {
        if (! ($request->isMethod('GET') || $request->isMethod('HEAD'))) {
            return false;
        }
        $name = Nav::routeName($request);
        if ($name === null) {
            return false;
        }
        foreach (self::PREFETCH as $allowed) {
            if (str_ends_with($allowed, '*') ? str_starts_with($name, mb_substr($allowed, 0, -1)) : $name === $allowed) {
                return true;
            }
        }

        return false;
    }

    public static function shellRoute(Request $request): bool
    {
        $route = $request->route();
        if (! $route instanceof Route) {
            return false;
        }
        $name = $route->getName();
        if (is_string($name) && (str_starts_with($name, 'admin.') || str_starts_with($name, 'j.') || str_starts_with($name, 'internal.'))) {
            return false;
        }
        if ($request->isMethod('GET') || $request->isMethod('HEAD')) {
            return TrackPageView::isPage($request) || ($name === null && $route->isFallback);
        }

        return $request->isMethod('POST') && is_string($name) && ! in_array($name, self::NATIVE, true) && ! in_array($name, self::MACHINE_POSTS, true);
    }

    /** @return 'navigate'|'prefetch'|null */
    private function purpose(Request $request): ?string
    {
        if ($request->headers->get(Nav::HEADER) !== Nav::MARKER) {
            return null;
        }
        if ($request->headers->get('Sec-Fetch-Dest') !== 'empty' || ! self::shellRoute($request) || ! Nav::enabled()) {
            $this->count('navigate', 'ignored');

            return null;
        }

        return $request->headers->get(Nav::PURPOSE) === 'prefetch' ? 'prefetch' : 'navigate';
    }

    private function answer(Request $request, Response $response, string $purpose): Response
    {
        if ($response->getStatusCode() === 204 && $response->headers->get(Nav::REFUSED) === 'refused') {
            $this->count($purpose, 'refused');

            return $response;
        }
        if ($response instanceof RedirectResponse || ($response->getStatusCode() >= 300 && $response->getStatusCode() < 400)) {
            $this->count($purpose, 'redirect');

            return self::vary($response);
        }
        $status = $response->getStatusCode();
        if (! in_array($status, Nav::STATUSES, true)) {
            $this->count($purpose, 'full');

            return self::unwrapped($response, $status);
        }
        $body = $response instanceof StreamedResponse || $response instanceof BinaryFileResponse ? false : $response->getContent();
        $envelope = is_string($body) ? Envelope::parse($body) : null;
        if ($envelope === null) {
            $this->count($purpose, 'fallback');

            return self::vary($response);
        }
        $class = Nav::higher(is_array($envelope['page']) && is_string($envelope['page']['class'] ?? null) ? $envelope['page']['class'] : 'public', Nav::pageClass($request, $response));
        if ($purpose === 'prefetch' && ($class === 'protected' || $class === 'secret')) {
            $this->count($purpose, 'refused');

            return self::refused();
        }
        try {
            $content = Envelope::with($envelope, ['status' => $status, 'url' => self::path($request), 'class' => $class]);
        } catch (InvalidArgumentException|JsonException) {
            $this->count($purpose, 'full');

            return self::unwrapped($response, $status);
        }
        $response->setContent($content);
        $response->setStatusCode(200);
        $headers = $response->headers;
        $headers->set('Content-Type', Nav::CONTENT_TYPE);
        $headers->set(Nav::HEADER, Nav::MARKER);
        $headers->set('X-Content-Type-Options', 'nosniff');
        $headers->set('Content-Security-Policy', Nav::POLICY);
        $headers->remove('ETag');
        $headers->remove('Last-Modified');
        $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);
        $ttl = PageCache::routeTtl($request);
        if ($class === 'public' && $status === 200 && $ttl !== null) {
            $headers->set('Cache-Control', 'public, max-age=0, s-maxage='.max(1, min(60, $ttl)));
        } else {
            $headers->set('Cache-Control', 'no-store, private');
        }
        if ($class === 'secret') {
            $headers->set(Secrets::HEADER, 'no');
        }
        $this->count($purpose, 'envelope');

        return self::vary($response);
    }

    private static function unwrapped(Response $response, int $status): Response
    {
        $answer = new HttpResponse('', $status, ['Content-Type' => self::UNWRAPPED_TYPE, 'Cache-Control' => 'no-store, private']);
        foreach ($response->headers->getCookies() as $cookie) {
            $answer->headers->setCookie($cookie);
        }
        $retry = $response->headers->get('Retry-After');
        if (is_string($retry) && preg_match('/\A[0-9]{1,5}\z/', $retry) === 1) {
            $answer->headers->set('Retry-After', $retry);
        }

        return self::vary($answer);
    }

    private static function path(Request $request): string
    {
        $path = $request->getPathInfo();

        return $path === '' ? '/' : $path;
    }

    public static function vary(Response $response): Response
    {
        $type = mb_strtolower((string) $response->headers->get('Content-Type', ''));
        if (str_starts_with($type, 'text/html') || str_starts_with($type, Nav::TYPE) || $response->isRedirection()
            || $response->headers->has(Nav::REFUSED) || $type === self::UNWRAPPED_TYPE) {
            $tokens = [];
            foreach ([...$response->getVary(), ...explode(',', Nav::VARY)] as $token) {
                $token = is_string($token) ? trim($token) : '';
                if ($token !== '' && ! in_array(mb_strtolower($token), array_map(mb_strtolower(...), $tokens), true)) {
                    $tokens[] = $token;
                }
            }
            $response->setVary($tokens);
        }

        return $response;
    }

    private static function label(string $route): bool
    {
        return preg_match('/\A[a-z0-9_.]{1,48}\z/', $route) === 1;
    }

    private function refuse(string $why): Response
    {
        $this->count('prefetch', $why === 'busy' ? 'busy' : 'refused');

        return self::refused();
    }

    private function count(string $purpose, string $outcome): void
    {
        $this->metrics->increment('doxland_web_nav_total', ['purpose' => $purpose, 'outcome' => $outcome]);
    }
}
