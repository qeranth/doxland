<?php

declare(strict_types=1);

namespace App\Api;

use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class Respond
{
    public const NO_STORE = 'no-store, private';

    public const SECRET = 'no-store, no-transform, private';

    public const PRIVATE_REVALIDATE = 'no-cache, private';

    public const PRIVATE_MINUTE = 'max-age=60, private';

    public const VARY = 'Accept-Encoding, Authorization, Cookie';

    public const FLAGS = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR;

    /**
     * @param  array<string, mixed>  $body
     * @param  array<string, string>  $headers
     */
    public static function json(array $body, int $status = 200, array $headers = []): JsonResponse
    {
        $response = new JsonResponse($body, $status, $headers + ['Cache-Control' => self::NO_STORE], self::FLAGS);
        $response->headers->set('Content-Type', 'application/json');

        return $response;
    }

    /** @param array<string, mixed> $body */
    public static function secret(array $body, int $status = 200): JsonResponse
    {
        return self::json($body, $status, ['Cache-Control' => self::SECRET]);
    }

    public static function noContent(): Response
    {
        return new Response('', 204);
    }

    public static function etag(string $bytes): string
    {
        return '"'.rtrim(strtr(base64_encode(mb_substr(hash('sha256', $bytes, true), 0, 16, '8bit')), '+/', '-_'), '=').'"';
    }

    /** @param array<string, mixed> $body */
    public static function cached(Request $request, array $body, string $cacheControl): JsonResponse|Response
    {
        $response = self::json($body, 200, ['Cache-Control' => $cacheControl]);
        $tag = self::etag((string) $response->getContent());
        $response->headers->set('ETag', $tag);
        if (self::matches($request->headers->get('If-None-Match'), $tag)) {
            return new Response('', 304, ['ETag' => $tag, 'Cache-Control' => $cacheControl]);
        }

        return $response;
    }

    public static function matches(?string $header, string $tag): bool
    {
        if ($header === null || $header === '' || mb_strlen($header, '8bit') > 2048) {
            return false;
        }
        foreach (explode(',', $header) as $candidate) {
            $candidate = trim($candidate);
            if ($candidate === '*' || $candidate === $tag || $candidate === 'W/'.$tag) {
                return true;
            }
        }

        return false;
    }
}
