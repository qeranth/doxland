<?php

declare(strict_types=1);

namespace App\Support\I18n;

use App\Http\Middleware\ResolveLocale;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Cookie;

final class LocaleCookie
{
    public const MINUTES = 525600;

    public static function make(Locale $locale, bool $secure): Cookie
    {
        if (preg_match(Locales::CODE, $locale->code) !== 1) {
            throw new InvalidArgumentException('Invalid locale code.');
        }

        return cookie(ResolveLocale::cookieName($secure), $locale->code, self::MINUTES, '/', null, $secure, true, false, 'lax');
    }
}
