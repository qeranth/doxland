<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

final class Link
{
    private const HREF = '#\Ahttps?://[A-Za-z0-9.-]+(?::[0-9]{1,5})?(?:[/?\#][\x21\x23-\x26\x28-\x3B\x3D\x3F-\x5B\x5D-\x5F\x61-\x7E]*)?\z#';

    public static function safe(string $href): bool
    {
        return mb_strlen($href, '8bit') <= Limits::URL_BYTES_MAX && preg_match(self::HREF, $href) === 1;
    }
}
