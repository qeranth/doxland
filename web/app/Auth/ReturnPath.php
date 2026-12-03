<?php

declare(strict_types=1);

namespace App\Auth;

use Illuminate\Http\Request;

final class ReturnPath
{
    public const FALLBACK = '/account';

    public const BACK = '#\A[A-Za-z0-9_][A-Za-z0-9_./-]{0,199}\z#';

    private const ACCOUNT = '#\A/(account|admin)(/[A-Za-z0-9_-]+)*\z#';

    private const SITE = '#\A/([A-Za-z0-9_-]+(/[A-Za-z0-9_.-]+)*)?\z#';

    public static function sanitise(mixed $path): string
    {
        return is_string($path) && self::matches($path, self::ACCOUNT) ? $path : self::FALLBACK;
    }

    public static function fromUrl(string $url, string $origin): string
    {
        if (! str_starts_with($url, $origin.'/')) {
            return self::FALLBACK;
        }

        return self::sanitise(mb_substr($url, mb_strlen($origin, '8bit'), null, '8bit'));
    }

    public static function afterLogin(Request $request): string
    {
        $intended = $request->session()->pull('url.intended');
        $origin = $request->getSchemeAndHttpHost();
        if (! is_string($intended) || ! str_starts_with($intended, $origin.'/')) {
            return self::FALLBACK;
        }
        $path = mb_substr($intended, mb_strlen($origin, '8bit'), null, '8bit');

        return self::onSite($path) ? $path : self::FALLBACK;
    }

    public static function remember(Request $request, string $path): void
    {
        if (self::onSite($path)) {
            $request->session()->put('url.intended', $request->getSchemeAndHttpHost().$path);
        }
    }

    public static function loginUrl(Request $request): string
    {
        $path = $request->path();
        if (($request->isMethod('GET') || $request->isMethod('HEAD')) && ! $request->expectsJson() && ! str_starts_with($path, 'j/')
            && self::onSite('/'.$path) && preg_match(self::BACK, $path) === 1) {
            return route('login.back', ['path' => $path]);
        }

        return route('login');
    }

    public static function onSite(string $path): bool
    {
        return self::matches($path, self::SITE) && ! str_contains($path, '..');
    }

    private static function matches(string $path, string $pattern): bool
    {
        return mb_strlen($path, '8bit') <= 300 && preg_match($pattern, $path) === 1;
    }
}
