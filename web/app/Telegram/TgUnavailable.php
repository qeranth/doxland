<?php

declare(strict_types=1);

namespace App\Telegram;

use App\Support\Internal\ServiceUnavailable;

final class TgUnavailable extends ServiceUnavailable
{
    public static function service(): string
    {
        return 'tg';
    }

    public function code(): string
    {
        return 'telegram_unavailable';
    }
}
