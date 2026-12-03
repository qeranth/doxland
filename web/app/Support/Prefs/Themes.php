<?php

declare(strict_types=1);

namespace App\Support\Prefs;

use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Cookie;

final class Themes
{
    public const ALL = ['classic', 'green', 'amber', 'ice', 'white'];

    public const FREE = ['classic', 'green'];

    public const DEFAULT = 'classic';

    public const MINUTES = 525600;

    /** @return non-empty-string */
    public static function cookieName(bool $secure): string
    {
        return $secure ? '__Host-doxland_theme' : 'doxland_theme';
    }

    /** @return value-of<self::ALL>|null */
    public static function parse(mixed $value): ?string
    {
        foreach (self::ALL as $theme) {
            if ($value === $theme) {
                return $theme;
            }
        }

        return null;
    }

    /**
     * @param  'rich'|'elite'|null  $rank
     * @return list<value-of<self::ALL>>
     */
    public static function usable(?string $rank): array
    {
        return $rank === 'rich' || $rank === 'elite' ? self::ALL : self::FREE;
    }

    /**
     * @param  'rich'|'elite'|null  $rank
     * @return value-of<self::ALL>
     */
    public static function effective(mixed $stored, ?string $rank): string
    {
        $theme = self::parse($stored);

        return $theme !== null && in_array($theme, self::usable($rank), true) ? $theme : self::DEFAULT;
    }

    /** @return value-of<self::FREE> */
    public static function guestTheme(Request $request): string
    {
        $theme = self::parse($request->cookies->get(self::cookieName(self::secure())));

        return $theme === 'green' ? 'green' : 'classic';
    }

    public static function cookie(string $theme): Cookie
    {
        $secure = self::secure();

        return cookie(self::cookieName($secure), self::parse($theme) ?? self::DEFAULT, self::MINUTES, '/', null, $secure, true, false, 'lax');
    }

    public static function secure(): bool
    {
        return (bool) config('session.secure');
    }
}
