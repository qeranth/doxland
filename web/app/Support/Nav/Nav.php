<?php

declare(strict_types=1);

namespace App\Support\Nav;

use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Http\Middleware\PageCache;
use App\Http\Middleware\StartSession;
use App\Support\Http\Secrets;
use App\Support\Integrity\Subresources;
use App\Support\Metrics;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Response;
use Throwable;

final class Nav
{
    public const HEADER = 'X-Doxland-Nav';

    public const PURPOSE = 'X-Doxland-Nav-Purpose';

    public const REFUSED = 'X-Doxland-Nav-Prefetch';

    public const TYPE = 'application/vnd.doxland.nav+json';

    public const CONTENT_TYPE = self::TYPE.'; charset=utf-8';

    public const VERSION = 1;

    public const MARKER = '1';

    public const VARY = 'X-Doxland-Nav, Accept-Encoding';

    public const POLICY = "default-src 'none'; frame-ancestors 'none'";

    public const STATUSES = [200, 400, 403, 404, 409, 410, 419, 422, 429, 503];

    public const CLASSES = ['public', 'private', 'protected', 'secret'];

    public const PURPOSES = ['navigate', 'prefetch'];

    public const ATTRIBUTE = 'doxland.nav';

    public const CLASS_ATTRIBUTE = 'doxland.page_class';

    public const SESSION_LABEL = "doxland-nav-session-v1\0";

    public const GUEST = 'guest';

    public const BROWSE = [
        'browse', 'browse.after', 'trending', 'best', 'best.week', 'following', 'following.after', 'archive', 'archive.after',
        'archive.kind', 'archive.kind.after', 'live', 'live.after', 'today', 'today.day', 'days', 'days.after',
    ];

    public const NEW = ['home', 'paste.new', 'paste.store'];

    public static function enabled(): bool
    {
        return config('doxland.nav') === 'on' && self::assets() !== null;
    }

    public static function fragment(Request $request): bool
    {
        return in_array($request->attributes->get(self::ATTRIBUTE), self::PURPOSES, true);
    }

    /** @return 'navigate'|'prefetch'|null */
    public static function purpose(Request $request): ?string
    {
        $purpose = $request->attributes->get(self::ATTRIBUTE);

        return $purpose === 'navigate' || $purpose === 'prefetch' ? $purpose : null;
    }

    public static function prefetch(Request $request): bool
    {
        return self::purpose($request) === 'prefetch';
    }

    public static function classify(Request $request, string $class): void
    {
        $rank = array_search($class, self::CLASSES, true);
        if (! is_int($rank)) {
            throw new InvalidArgumentException('Unknown page class.');
        }
        $current = $request->attributes->get(self::CLASS_ATTRIBUTE);
        $currentRank = is_string($current) ? array_search($current, self::CLASSES, true) : false;
        if (! is_int($currentRank) || $rank > $currentRank) {
            $request->attributes->set(self::CLASS_ATTRIBUTE, $class);
        }
    }

    /** @return 'public'|'private'|'protected'|'secret' */
    public static function pageClass(Request $request, ?Response $response = null): string
    {
        $declared = $request->attributes->get(self::CLASS_ATTRIBUTE);
        $floor = self::floor($request, $response);

        return self::higher(is_string($declared) && in_array($declared, self::CLASSES, true) ? $declared : 'public', $floor);
    }

    /** @return 'public'|'private'|'protected'|'secret' */
    public static function higher(string $a, string $b): string
    {
        $rankA = array_search($a, self::CLASSES, true);
        $rankB = array_search($b, self::CLASSES, true);
        if (! is_int($rankA) || ! is_int($rankB)) {
            throw new InvalidArgumentException('Unknown page class.');
        }

        return self::CLASSES[max($rankA, $rankB)];
    }

    public static function marker(Request $request): ?string
    {
        if (! $request->hasSession() || ! self::signedIn($request)) {
            return null;
        }
        $marker = Authenticator::keyringMarker($request);
        if ($marker === null) {
            $marker = AccountKeys::encode(random_bytes(32));
            $request->session()->put(Authenticator::KEYRING_MARKER, $marker);
        }

        return $marker;
    }

    public static function session(Request $request): string
    {
        $marker = self::marker($request);

        return $marker === null ? self::GUEST : self::digest($marker);
    }

    public static function digest(string $marker): string
    {
        $bytes = preg_match(AccountKeys::PROOF, $marker) === 1 ? base64_decode(strtr($marker, '-_', '+/'), true) : false;
        if (! is_string($bytes) || mb_strlen($bytes, '8bit') !== 32) {
            throw new InvalidArgumentException('A session marker is 32 bytes in base64url.');
        }

        return rtrim(strtr(base64_encode(mb_substr(hash('sha256', self::SESSION_LABEL.$bytes, true), 0, 16, '8bit')), '+/', '-_'), '=');
    }

    public static function assets(): ?string
    {
        $manifest = app(Subresources::class)->manifest();

        return $manifest !== null && $manifest->digestValid ? $manifest->digest : null;
    }

    /** @return 'new'|'browse'|'search'|null */
    public static function section(?string $route): ?string
    {
        if ($route === null) {
            return null;
        }
        if (in_array($route, self::NEW, true)) {
            return 'new';
        }
        if (in_array($route, self::BROWSE, true)) {
            return 'browse';
        }

        return $route === 'search' || str_starts_with($route, 'search.') ? 'search' : null;
    }

    /** @return 'login'|'inbox'|'me'|null */
    public static function account(?string $route): ?string
    {
        return match (true) {
            $route === null => null,
            $route === 'login' || str_starts_with($route, 'login.') => 'login',
            $route === 'inbox' || str_starts_with($route, 'inbox.') => 'inbox',
            str_starts_with($route, 'account.') => 'me',
            default => null,
        };
    }

    public static function routeName(Request $request): ?string
    {
        $route = $request->route();
        $name = $route instanceof Route ? $route->getName() : null;

        return is_string($name) ? $name : null;
    }

    /** @return 'public'|'private'|'secret' */
    public static function floor(Request $request, ?Response $response = null): string
    {
        $secret = $response !== null
            ? Secrets::carried($request, $response)
            : $request->attributes->has(Secrets::ATTRIBUTE) || in_array(self::routeName($request), Secrets::ROUTES, true);
        if ($secret) {
            return 'secret';
        }
        $public = ($request->isMethod('GET') || $request->isMethod('HEAD')) && PageCache::routeTtl($request) !== null
            && ! self::signedIn($request) && ($response === null || $response->getStatusCode() === 200);

        return $public ? 'public' : 'private';
    }

    private static function signedIn(Request $request): bool
    {
        if (StartSession::isGuest($request) || ! $request->hasSession()) {
            return false;
        }
        try {
            return $request->user() !== null;
        } catch (Throwable $failure) {
            app(Metrics::class)->degraded('database', 'nav_viewer', $failure);

            return true;
        }
    }
}
