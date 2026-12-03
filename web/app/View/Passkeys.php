<?php

declare(strict_types=1);

namespace App\View;

use App\Support\Onion;

final class Passkeys
{
    public static function offered(): bool
    {
        $url = config('app.url');
        $host = is_string($url) ? parse_url($url, PHP_URL_HOST) : null;
        if (! is_string($host) || $host === '' || Onion::via(request())) {
            return false;
        }

        return filter_var(trim($host, '[]'), FILTER_VALIDATE_IP) === false;
    }
}
