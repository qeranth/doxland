<?php

declare(strict_types=1);

namespace App\Auth;

use Illuminate\Support\Facades\DB;

final class UsernamePolicy
{
    public const PATTERN = '/\A[a-z0-9_]{3,24}\z/';

    public const RESERVED = [
        'admin', 'administrator', 'root', 'system', 'doxland', 'staff', 'mod', 'moderator', 'support',
        'abuse', 'security', 'api', 'anon', 'anonymous', 'null', 'undefined', 'deleted', 'guest', 'www',
        'help', 'info', 'contact', 'official', 'owner', 'service', 'scanner',
        'new', 'requests', 'messages', 'crew', 'crews', 'live', 'today', 'days',
    ];

    public static function normalise(string $input): string
    {
        return strtr($input, 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz');
    }

    public static function isWellFormed(string $username): bool
    {
        return preg_match(self::PATTERN, $username) === 1;
    }

    public static function skeleton(string $username): string
    {
        $joined = strtr(str_replace('_', '', $username), ['rn' => 'm', 'vv' => 'w', 'cl' => 'd']);

        return strtr($joined, '01l2345789', 'oiizeastbg');
    }

    public static function isReserved(string $username): bool
    {
        $skeleton = self::skeleton($username);
        foreach (self::RESERVED as $reserved) {
            if ($skeleton === self::skeleton($reserved)) {
                return true;
            }
        }

        return false;
    }

    public static function violation(string $username): ?string
    {
        if (! self::isWellFormed($username)) {
            return 'username_format';
        }
        if (self::isReserved($username)) {
            return 'username_reserved';
        }
        if (self::isTaken($username)) {
            return 'username_taken';
        }

        return null;
    }

    public static function isTaken(string $username): bool
    {
        $row = DB::selectOne(
            <<<'SQL'
                SELECT EXISTS (SELECT 1 FROM users WHERE username = ?)
                    OR EXISTS (SELECT 1 FROM retired_usernames WHERE username = ?) AS taken
                SQL,
            [$username, $username],
        );

        return is_object($row) && ($row->taken ?? false) === true;
    }

    public static function lock(string $username): void
    {
        DB::select('SELECT pg_advisory_xact_lock(7202, hashtext(?))', [$username]);
    }
}
