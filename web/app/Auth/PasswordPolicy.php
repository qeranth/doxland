<?php

declare(strict_types=1);

namespace App\Auth;

use RuntimeException;

final class PasswordPolicy
{
    public const MIN_CHARS = 10;

    public const MAX_CHARS = 128;

    public const MAX_BYTES = 512;

    private const COMMON_FILE_MAX_BYTES = 1_048_576;

    private const COMMON_MAX_ENTRIES = 20_000;

    /** @var array<string, true>|null */
    private static ?array $common = null;

    public static function violation(#[\SensitiveParameter] string $password, string $username): ?string
    {
        if (mb_strlen($password, '8bit') > self::MAX_BYTES) {
            return 'password_too_long';
        }
        if (! mb_check_encoding($password, 'UTF-8') || preg_match('/[\p{Cc}\x{2028}\x{2029}]/u', $password) === 1) {
            return 'password_invalid';
        }
        $length = mb_strlen($password);
        if ($length < self::MIN_CHARS) {
            return 'password_too_short';
        }
        if ($length > self::MAX_CHARS) {
            return 'password_too_long';
        }
        if (password_get_info($password)['algo'] !== null) {
            return 'password_invalid';
        }
        $lower = mb_strtolower($password, 'UTF-8');
        if ($username !== '' && $lower === $username) {
            return 'password_is_username';
        }
        if (isset(self::commonPasswords()[$lower])) {
            return 'password_common';
        }

        return null;
    }

    /** @return array<string, true> */
    private static function commonPasswords(): array
    {
        if (self::$common !== null) {
            return self::$common;
        }
        $path = resource_path('data/common-passwords.txt');
        $size = is_file($path) ? filesize($path) : false;
        if ($size === false || $size > self::COMMON_FILE_MAX_BYTES) {
            throw new RuntimeException('The common password list is missing or too large.');
        }
        $lines = file($path, FILE_IGNORE_NEW_LINES | FILE_SKIP_EMPTY_LINES);
        if ($lines === false || $lines === [] || count($lines) > self::COMMON_MAX_ENTRIES) {
            throw new RuntimeException('The common password list is unreadable.');
        }
        $set = [];
        foreach ($lines as $line) {
            $set[mb_strtolower(trim($line), 'UTF-8')] = true;
        }

        return self::$common = $set;
    }
}
