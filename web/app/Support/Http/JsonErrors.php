<?php

declare(strict_types=1);

namespace App\Support\Http;

use App\Auth\Text;
use App\Core\CoreResponse;
use App\Support\Refusals;
use Illuminate\Http\JsonResponse;
use InvalidArgumentException;

final class JsonErrors
{
    public const PASSED = [400, 403, 404, 409, 410, 413, 422, 429, 503];

    public const KEPT = ['code', 'reason', 'fields', 'retry_after', 'versions', 'devices', 'current'];

    public const CODE = '/\A[a-z][a-z0-9_]{0,47}\z/';

    public static function code(int $status, string $code, ?int $retryAfter = null): JsonResponse
    {
        if (preg_match(self::CODE, $code) !== 1 || $status < 400 || $status > 599) {
            throw new InvalidArgumentException('Invalid error code.');
        }
        $retryAfter = $retryAfter === null ? null : max(1, min(3600, $retryAfter));
        $error = ['code' => $code, 'message' => self::message($code, $retryAfter)];
        $headers = ['Cache-Control' => 'no-store, private'];
        if ($retryAfter !== null) {
            $error['retry_after'] = $retryAfter;
            $headers['Retry-After'] = (string) $retryAfter;
        }

        return response()->json(['error' => $error], $status, $headers);
    }

    public static function message(string $code, ?int $retryAfter = null): string
    {
        if ($code === 'rate_limited') {
            return Text::get('public.errors.rate_limited', ['seconds' => $retryAfter ?? 60]);
        }

        return Text::code($code);
    }

    public static function of(CoreResponse $response): JsonResponse
    {
        $status = in_array($response->status, self::PASSED, true) ? $response->status : 502;
        $raw = $response->json['error'] ?? null;
        $error = [];
        if (is_array($raw)) {
            foreach (self::KEPT as $key) {
                if (array_key_exists($key, $raw)) {
                    $error[$key] = $raw[$key];
                }
            }
        }
        $error['code'] = $response->errorCode() ?? ($status === 502 ? 'unavailable' : 'refused');
        $error['message'] = $status === 502 ? self::message('unavailable') : Refusals::message($response);
        $headers = ['Cache-Control' => 'no-store, private'];
        if ($status === 429 || $status === 503) {
            $headers['Retry-After'] = (string) Refusals::retryAfter($response);
        }

        return response()->json(['error' => $error], $status, $headers);
    }
}
