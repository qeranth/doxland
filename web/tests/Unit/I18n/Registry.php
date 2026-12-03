<?php

declare(strict_types=1);

namespace Tests\Unit\I18n;

use App\Support\I18n\Locales;
use RuntimeException;

final class Registry
{
    public static function locales(): Locales
    {
        $config = require dirname(__DIR__, 3).'/config/doxland.php';
        if (! is_array($config)) {
            throw new RuntimeException('config/doxland.php must return an array');
        }

        return Locales::fromConfig($config['locales'] ?? null, $config['fallback_locale'] ?? null);
    }
}
