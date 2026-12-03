<?php

declare(strict_types=1);

namespace App\Support;

use App\Core\Data\Grant;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Cookie;

final class ViewGrants
{
    public const COOKIE = 'doxland_grant';

    private const PASTE_ID = '/\A[0-9A-Za-z]{12}\z/';

    public static function get(Request $request, string $pasteId): ?string
    {
        if (preg_match(self::PASTE_ID, $pasteId) !== 1) {
            return null;
        }
        $token = $request->cookies->get(self::COOKIE);

        return is_string($token) && Grant::valid($token, CarbonImmutable::now()->getTimestamp()) ? $token : null;
    }

    public static function cookie(string $pasteId, string $token, bool $secure): Cookie
    {
        $now = CarbonImmutable::now()->getTimestamp();
        $expiry = Grant::expiry($token);
        if (preg_match(self::PASTE_ID, $pasteId) !== 1 || $expiry === null || ! Grant::valid($token, $now)) {
            throw new InvalidArgumentException('A view grant cookie needs a valid grant.');
        }

        return new Cookie(self::COOKIE, $token, $expiry, '/p/'.$pasteId, null, $secure, true, false, Cookie::SAMESITE_STRICT);
    }

    public static function forget(string $pasteId, bool $secure): Cookie
    {
        if (preg_match(self::PASTE_ID, $pasteId) !== 1) {
            throw new InvalidArgumentException('Invalid paste id.');
        }

        return new Cookie(self::COOKIE, '', 1, '/p/'.$pasteId, null, $secure, true, false, Cookie::SAMESITE_STRICT);
    }
}
