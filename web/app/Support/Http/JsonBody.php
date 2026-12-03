<?php

declare(strict_types=1);

namespace App\Support\Http;

use Illuminate\Http\Request;
use JsonException;

final class JsonBody
{
    /**
     * @param  int<1, 32>  $depth
     * @return array<string, mixed>|null
     */
    public static function object(Request $request, int $maxBytes, int $depth = 8): ?array
    {
        $type = mb_strtolower(trim(explode(';', (string) $request->headers->get('Content-Type', ''), 2)[0]));
        $raw = $request->getContent();
        if ($type !== 'application/json' || $raw === '' || mb_strlen($raw, '8bit') > $maxBytes) {
            return null;
        }
        try {
            $decoded = json_decode($raw, true, $depth, JSON_THROW_ON_ERROR | JSON_BIGINT_AS_STRING);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($decoded) || ($decoded !== [] && array_is_list($decoded))) {
            return null;
        }
        $out = [];
        foreach ($decoded as $key => $value) {
            if (! is_string($key)) {
                return null;
            }
            $out[$key] = $value;
        }

        return $out;
    }

    /**
     * @param  array<string, mixed>  $body
     * @param  list<string>  $allowed
     */
    public static function only(array $body, array $allowed): bool
    {
        return array_diff(array_keys($body), $allowed) === [];
    }
}
