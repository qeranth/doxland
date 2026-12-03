<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Keyd\KeydUnavailable;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Support\CodePrefs;
use App\Support\Metrics;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use App\Support\ValkeyHealth;
use Closure;
use Illuminate\Auth\AuthManager;
use Illuminate\Contracts\Cache\Lock;
use Illuminate\Contracts\Cache\LockProvider;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Http\Response as HtmlResponse;
use Illuminate\Routing\Route;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Sleep;
use JsonException;
use Symfony\Component\HttpFoundation\BinaryFileResponse;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpFoundation\StreamedResponse;
use Throwable;

final class PageCache
{
    public const ROUTES = [
        'archive' => 5,
        'archive.after' => 5,
        'archive.kind' => 5,
        'archive.kind.after' => 5,
        'user.show' => 5,
        'user.show.after' => 5,
        'docs.api' => 5,
        'docs.cli' => 5,
        'tos' => 5,
        'privacy' => 5,
        'contact' => 5,
        'verify' => 5,
        'onion' => 5,
        'trending' => 30,
        'ranks' => 30,
        'stats' => 60,
        'collection.show' => 5,
        'collection.page' => 5,
        'user.collections' => 5,
        'user.collections.after' => 5,
        'paste.forks' => 5,
        'paste.forks.after' => 5,
        'paste.embed' => 10,
        'browse' => 5,
        'browse.after' => 5,
        'best' => 60,
        'best.week' => 60,
        'contest' => 30,
        'contest.week' => 30,
        'contests' => 30,
        'contests.after' => 30,
        'tools.banner' => 60,
        'keyboard' => 60,
        'j.recent' => 5,
        'j.peek' => 30,
        'live' => 5,
        'live.after' => 5,
        'j.live' => 5,
        'today' => 60,
        'today.day' => 60,
        'days' => 60,
        'days.after' => 60,
        'rules' => 5,
    ];

    public const ENVELOPE_VARIANT = 'nav1';

    public const COOKIE_BLIND = ['paste.embed'];

    public const STORED_HEADERS = [
        'Cache-Control' => '/\A(?:(?:public|private), max-age=[0-9]{1,5}|max-age=[0-9]{1,5}, (?:public|private))\z/',
        'X-Robots-Tag' => '/\Anoindex\z/',
    ];

    public const MAX_BODY_BYTES = 524_288;

    public const LOCK_SECONDS = 2;

    public const WAIT_MS = 500;

    public const PLACEHOLDER = '__DOXLAND_CSP_NONCE__';

    public const GUEST_FIELD = '<input type="hidden" name="_token" value="'.MaskTokens::MARKER.'" autocomplete="off">';

    public const GUEST_META = '<meta name="csrf-token" content="'.MaskTokens::MARKER.'">';

    public const SERVED = 'doxland.page_cache_served';

    public const POLL_FIRST_MS = 5;

    public const POLL_MAX_MS = 50;

    public function __construct(
        private readonly Cache $cache,
        private readonly Vite $vite,
        private readonly ValkeyHealth $valkey,
        private readonly Metrics $metrics,
        private readonly Config $config,
        private readonly Application $app,
        private readonly AuthManager $auth,
    ) {}

    public static function routeTtl(Request $request): ?int
    {
        $route = $request->route();
        $name = $route instanceof Route ? $route->getName() : null;

        return is_string($name) ? (self::ROUTES[$name] ?? null) : null;
    }

    public static function signedIn(AuthManager $auth): bool
    {
        return $auth->hasResolvedGuards() && $auth->guard()->hasUser();
    }

    public static function key(string $route, string $path, string $locale, CodePrefs $prefs, string $theme, bool $shortcuts, string $origin, bool $envelope = false): string
    {
        return 'page:v3:'.hash('sha256', $route.'|'.$path.'|'.$locale.'|'.$prefs->value().'|'.$theme.'|'.($shortcuts ? 'k1' : 'k0').'|'.$origin
            .($envelope ? '|'.self::ENVELOPE_VARIANT : ''));
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $ttl = self::routeTtl($request);
        $route = $request->route();
        $name = $route instanceof Route ? (string) $route->getName() : '';
        if ($ttl === null || ! ($request->isMethod('GET') || $request->isMethod('HEAD'))) {
            return $next($request);
        }
        $blind = in_array($name, self::COOKIE_BLIND, true);
        if (! ($blind || $this->anonymous($request)) || ! $this->valkey->available()) {
            $this->count($name, 'bypass');

            return $next($request);
        }
        $prefs = $blind ? CodePrefs::defaults() : CodePrefs::fromRequest($request);
        $theme = $blind ? Themes::DEFAULT : Themes::guestTheme($request);
        $shortcuts = $blind || Shortcuts::fromCookie($request);
        $envelope = Nav::fragment($request);
        $key = self::key($name, $request->getPathInfo(), $this->app->getLocale(), $prefs, $theme, $shortcuts, $request->getSchemeAndHttpHost(), $envelope);
        try {
            $entry = $this->read($key);
        } catch (KeydUnavailable $failure) {
            $this->metrics->degraded('keyd', 'page_cache', $failure);
            $this->count($name, 'bypass');

            return $next($request);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
            $this->count($name, 'bypass');

            return $next($request);
        }
        $served = $entry === null ? null : $this->serve($request, $entry, $envelope);
        if ($served !== null) {
            $this->count($name, 'hit');
            $request->attributes->set(self::SERVED, true);

            return $served;
        }

        $lock = $this->lock($key);
        if ($lock === null) {
            $this->count($name, 'bypass');

            return $next($request);
        }
        $owner = false;
        try {
            $owner = $lock->get() !== false;
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
        if (! $owner) {
            foreach (self::pauses() as $pause) {
                Sleep::for($pause)->milliseconds();
                try {
                    $entry = $this->read($key);
                } catch (KeydUnavailable $failure) {
                    $this->metrics->degraded('keyd', 'page_cache', $failure);
                    break;
                } catch (Throwable $exception) {
                    $this->valkey->failed($exception);
                    break;
                }
                $served = $entry === null ? null : $this->serve($request, $entry, $envelope);
                if ($served !== null) {
                    $this->count($name, 'hit');
                    $request->attributes->set(self::SERVED, true);

                    return $served;
                }
            }
            $this->count($name, 'miss');

            return $next($request);
        }

        try {
            $response = $next($request);
            $this->count($name, $this->store($request, $key, $name, $ttl, $response, $envelope) ? 'miss' : 'refused');

            return $response;
        } finally {
            try {
                $lock->release();
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }
    }

    /** @return array{type: string, body: string, headers: array<string, string>}|null */
    private function read(string $key): ?array
    {
        $raw = $this->cache->get($key);
        if ($raw === null) {
            return null;
        }
        $opened = $this->app->make(EpochSeals::class)->open(Purpose::Cache, $key, $raw);
        if ($opened === null) {
            return null;
        }
        try {
            $value = json_decode($opened, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }

        return self::entry($value);
    }

    /** @return array{type: string, body: string, headers: array<string, string>}|null */
    public static function entry(mixed $value): ?array
    {
        if (! is_array($value) || ($value['v'] ?? null) !== 1) {
            return null;
        }
        $type = $value['type'] ?? null;
        $body = $value['body'] ?? null;
        if (! is_string($type) || ! self::cacheableType($type) || mb_strlen($type, '8bit') > 64
            || ! is_string($body) || mb_strlen($body, '8bit') > self::MAX_BODY_BYTES) {
            return null;
        }
        $headers = self::storedHeaders($value['headers'] ?? []);

        return $headers === null ? null : ['type' => $type, 'body' => $body, 'headers' => $headers];
    }

    /** @return array<string, string>|null */
    public static function storedHeaders(mixed $headers): ?array
    {
        if (! is_array($headers)) {
            return null;
        }
        $out = [];
        foreach ($headers as $name => $value) {
            $pattern = is_string($name) ? (self::STORED_HEADERS[$name] ?? null) : null;
            if ($pattern === null || ! is_string($value) || preg_match($pattern, $value) !== 1) {
                return null;
            }
            $out[$name] = $value;
        }

        return $out;
    }

    public static function cacheable(Response $response, string $nonce, bool $envelope = false): ?string
    {
        if ($response->getStatusCode() !== 200 || $response instanceof StreamedResponse || $response instanceof BinaryFileResponse) {
            return null;
        }
        $type = (string) $response->headers->get('Content-Type', '');
        if (! self::cacheableType($type) || $response->headers->getCookies() !== [] || $response->headers->has('Set-Cookie')) {
            return null;
        }
        $body = $response->getContent();
        if (! is_string($body) || $body === '' || mb_strlen($body, '8bit') > self::MAX_BODY_BYTES) {
            return null;
        }
        $html = str_starts_with(mb_strtolower($type), 'text/html');
        $checked = $envelope ? Envelope::main($body) : $body;
        if ($checked === null || str_contains($checked, 'name="_token"') || ($html && mb_stripos($checked, 'csrf') !== false)
            || str_contains($body, self::PLACEHOLDER) || preg_match('/\A[A-Za-z0-9+\/]{22}==\z/', $nonce) !== 1) {
            return null;
        }

        return str_replace($nonce, self::PLACEHOLDER, $body);
    }

    private function anonymous(Request $request): bool
    {
        if ($request->headers->has('Authorization') || self::signedIn($this->auth)) {
            return false;
        }
        $secure = (bool) $this->config->get('session.secure');
        $allowed = [ResolveLocale::cookieName($secure), CodePrefs::cookieName($secure), Themes::cookieName($secure), Shortcuts::cookieName($secure)];
        foreach ($request->cookies->keys() as $name) {
            if (! in_array($name, $allowed, true)) {
                return false;
            }
        }

        return true;
    }

    /** @param array{type: string, body: string, headers: array<string, string>} $entry */
    private function serve(Request $request, array $entry, bool $envelope): ?Response
    {
        $body = str_replace(self::PLACEHOLDER, $this->vite->cspNonce() ?? '', $entry['body']);
        $marked = $envelope ? str_contains((string) Envelope::main($body), MaskTokens::MARKER) : str_contains($body, MaskTokens::MARKER);
        if ($marked) {
            $request->attributes->set(MaskTokens::ETAG_SOURCE, MaskTokens::guestEtagSource($entry['body']));
            $masks = $this->app->make(MaskTokens::class);
            $body = $envelope ? $masks->bindGuestEnvelope($body, $request->getSchemeAndHttpHost()) : $masks->bindGuestForms($body, $request->getSchemeAndHttpHost());
        }
        if ($body === null || ($envelope && Envelope::parse($body) === null)) {
            return null;
        }

        return new HtmlResponse($body, 200, ['Content-Type' => $entry['type']] + $entry['headers']);
    }

    public static function cacheableGuestSource(Response $response, string $source, string $nonce, bool $envelope = false): ?string
    {
        $type = (string) $response->headers->get('Content-Type', '');
        $body = $response->getContent();
        $checked = $envelope ? Envelope::main($source) : $source;
        if ($response->getStatusCode() !== 200 || $response instanceof StreamedResponse || $response instanceof BinaryFileResponse
            || ! str_starts_with(mb_strtolower($type), 'text/html') || $response->headers->getCookies() !== [] || $response->headers->has('Set-Cookie')
            || ! is_string($body) || str_contains($body, self::PLACEHOLDER) || preg_match('/\A[A-Za-z0-9+\/]{22}==\z/', $nonce) !== 1
            || mb_strlen($source, '8bit') > self::MAX_BODY_BYTES || $checked === null || ! str_contains($checked, MaskTokens::MARKER)) {
            return null;
        }
        $rest = str_replace([self::GUEST_FIELD, self::GUEST_META], '', $checked);
        if (str_contains($rest, MaskTokens::MARKER) || str_contains($rest, 'name="_token"') || mb_stripos($rest, 'csrf') !== false) {
            return null;
        }

        return $source;
    }

    private function store(Request $request, string $key, string $route, int $ttl, Response $response, bool $envelope): bool
    {
        $nonce = $this->vite->cspNonce();
        $nonce = is_string($nonce) ? $nonce : '';
        $body = self::cacheable($response, $nonce, $envelope);
        $source = $request->attributes->get(MaskTokens::CACHE_SOURCE);
        if ($body === null && is_string($source) && $request->attributes->get(MaskTokens::ONE_TIME) !== true) {
            $body = self::cacheableGuestSource($response, $source, $nonce, $envelope);
        }
        if ($body === null) {
            $content = $response->getContent();
            if (! is_string($source) && $response->getStatusCode() === 200 && is_string($content) && str_contains($content, 'name="_token"')) {
                Log::warning('page cache refused a page with a form', ['kind' => 'form_on_cacheable_page', 'route' => $route]);
            }

            return false;
        }
        $headers = [];
        if (in_array($route, self::COOKIE_BLIND, true)) {
            foreach (array_keys(self::STORED_HEADERS) as $name) {
                $value = $response->headers->get($name);
                if (is_string($value)) {
                    $headers[$name] = $value;
                }
            }
            if (self::storedHeaders($headers) === null) {
                return false;
            }
        }
        try {
            $entry = json_encode(['v' => 1, 'type' => (string) $response->headers->get('Content-Type'), 'body' => $body, 'headers' => $headers], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return false;
        }
        try {
            $sealed = $this->app->make(EpochSeals::class)->seal(Purpose::Cache, $key, $entry);
        } catch (KeydUnavailable $failure) {
            $this->metrics->degraded('keyd', 'page_cache', $failure);

            return false;
        }
        try {
            $this->cache->put($key, $sealed, $ttl);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return false;
        }

        return true;
    }

    public static function cacheableType(string $type): bool
    {
        $type = mb_strtolower($type);

        return str_starts_with($type, 'text/html') || str_starts_with($type, 'application/json');
    }

    /** @return list<int> */
    public static function pauses(): array
    {
        $pauses = [];
        $waited = 0;
        for ($pause = self::POLL_FIRST_MS; $waited < self::WAIT_MS; $pause = min($pause * 2, self::POLL_MAX_MS)) {
            $pause = min($pause, self::WAIT_MS - $waited);
            $pauses[] = $pause;
            $waited += $pause;
        }

        return $pauses;
    }

    private function lock(string $key): ?Lock
    {
        $store = $this->cache->getStore();
        if (! $store instanceof LockProvider) {
            return null;
        }
        try {
            return $store->lock($key.':lock', self::LOCK_SECONDS);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
    }

    private function count(string $route, string $result): void
    {
        $this->metrics->increment('doxland_web_page_cache_total', ['route' => $route, 'result' => $result]);
    }
}
