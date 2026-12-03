<?php

declare(strict_types=1);

namespace App\Keyd;

enum Purpose: int
{
    case WebLogin = 4;
    case Ip = 7;
    case WebCache = 9;
    case WebSession = 10;

    public function label(): string
    {
        return match ($this) {
            self::WebLogin => 'web.login',
            self::Ip => 'ip',
            self::WebCache => 'web.cache',
            self::WebSession => 'web.session',
        };
    }

    public function epochSeconds(): ?int
    {
        return match ($this) {
            self::WebLogin => null,
            self::Ip, self::WebSession => 86400,
            self::WebCache => 3600,
        };
    }

    public function epochAt(int $unixSeconds): int
    {
        $length = $this->epochSeconds();
        if ($length === null) {
            return 0;
        }

        return intdiv(max(0, $unixSeconds), $length);
    }
}
