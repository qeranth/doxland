<?php

declare(strict_types=1);

namespace App\Support\Prefs;

use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Cookie;

final class Shortcuts
{
    /** @return non-empty-string */
    public static function cookieName(bool $secure): string
    {
        return $secure ? '__Host-doxland_keys' : 'doxland_keys';
    }

    public static function fromCookie(Request $request): bool
    {
        return $request->cookies->get(self::cookieName(Themes::secure())) !== '0';
    }

    public static function parse(mixed $value): ?bool
    {
        return match ($value) {
            '1' => true,
            '0' => false,
            default => null,
        };
    }

    public static function cookie(bool $on): Cookie
    {
        $secure = Themes::secure();

        return cookie(self::cookieName($secure), $on ? '1' : '0', Themes::MINUTES, '/', null, $secure, true, false, 'lax');
    }
}
