<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;

final class JsonScript
{
    public static function encode(mixed $value): HtmlString
    {
        return new HtmlString(json_encode(
            $value,
            JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR,
        ));
    }
}
