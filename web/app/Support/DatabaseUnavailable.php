<?php

declare(strict_types=1);

namespace App\Support;

use Illuminate\Database\LostConnectionException;
use PDOException;
use Throwable;

final class DatabaseUnavailable
{
    public const RETRY_AFTER = 30;

    private const STATES = '/SQLSTATE\[(?:08[0-9A-Z]{3}|57P0[1-3]|57014|55P03|53300|53400)\]/';

    private const MAX_DEPTH = 6;

    public static function state(Throwable $exception): ?string
    {
        $current = $exception;
        for ($depth = 0; $current !== null && $depth < self::MAX_DEPTH; $depth++) {
            if ($current instanceof PDOException && preg_match('/SQLSTATE\[([0-9A-Z]{5})\]/', mb_substr($current->getMessage(), 0, 256), $match) === 1) {
                return $match[1];
            }
            $current = $current->getPrevious();
        }

        return null;
    }

    public static function matches(Throwable $exception): bool
    {
        $current = $exception;
        for ($depth = 0; $current !== null && $depth < self::MAX_DEPTH; $depth++) {
            if ($current instanceof LostConnectionException) {
                return true;
            }
            if ($current instanceof PDOException
                && preg_match(self::STATES, mb_substr($current->getMessage(), 0, 256)) === 1) {
                return true;
            }
            $current = $current->getPrevious();
        }

        return false;
    }
}
