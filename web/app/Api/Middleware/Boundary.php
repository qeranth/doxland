<?php

declare(strict_types=1);

namespace App\Api\Middleware;

use App\Api\ApiError;
use App\Api\Errors;
use App\Api\Operation;
use App\Api\Respond;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Http\Secrets;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;
use Throwable;

final class Boundary
{
    public const MAX_QUERY_BYTES = 2048;

    public const MAX_BODY_BYTES = 13_631_488;

    public const METHODS = ['GET', 'HEAD', 'POST', 'PUT', 'PATCH', 'DELETE'];

    public static function on(): bool
    {
        return config('doxland.api_session') === 'on';
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);
        try {
            $this->check($request);
            $response = $next($request);
        } catch (Throwable $exception) {
            $response = Errors::from($exception);
        }
        $headers = $response->headers;
        if (! $headers->has('Cache-Control') || ($headers->get('Cache-Control') === 'no-cache, private' && ! $headers->has('ETag'))) {
            $headers->set('Cache-Control', Respond::NO_STORE);
        }
        $headers->set('Vary', Respond::VARY);
        if ($headers->get('Cache-Control') === Respond::SECRET) {
            $headers->set(Secrets::HEADER, 'no');
        }

        return $response;
    }

    private function check(Request $request): void
    {
        if (! self::on()) {
            throw ApiError::notFound();
        }
        $method = $request->getMethod();
        if (! in_array($method, self::METHODS, true)) {
            throw ApiError::methodNotAllowed([]);
        }
        if ($request->headers->has('Authorization')) {
            throw ApiError::badRequest('credentials_conflict');
        }
        $query = self::queryString($request);
        if (mb_strlen($query, '8bit') > self::MAX_QUERY_BYTES) {
            throw ApiError::badRequest();
        }
        self::checkQuery($query);
        $length = $request->headers->get('Content-Length');
        $raw = $request->getContent();
        $size = mb_strlen($raw, '8bit');
        if ($size > self::MAX_BODY_BYTES || ($length !== null && (! ctype_digit($length) || (int) $length > self::MAX_BODY_BYTES))) {
            throw ApiError::tooLarge();
        }
        if (in_array($method, ['GET', 'HEAD', 'DELETE'], true) && $size > 0) {
            throw ApiError::badRequest();
        }
    }

    public static function queryString(Request $request): string
    {
        $query = $request->server->get('QUERY_STRING', '');

        return is_string($query) ? $query : '';
    }

    public static function isJson(Request $request): bool
    {
        $type = mb_strtolower(trim((string) $request->headers->get('Content-Type', '')));

        return $type === 'application/json' || preg_match('/\Aapplication\/json\s*;\s*charset\s*=\s*"?utf-8"?\z/', $type) === 1;
    }

    private static function checkQuery(string $query): void
    {
        if ($query === '') {
            return;
        }
        $seen = [];
        foreach (explode('&', $query) as $pair) {
            [$name] = explode('=', $pair, 2);
            $name = rawurldecode($name);
            if ($name === '' || preg_match('/\A[a-z][a-z0-9_]{0,31}\z/', $name) !== 1 || isset($seen[$name])) {
                throw ApiError::badRequest();
            }
            $seen[$name] = true;
        }
    }

    public static function bodyLimit(Operation $operation, Request $request): void
    {
        if (mb_strlen($request->getContent(), '8bit') > $operation->bodyMax) {
            throw ApiError::tooLarge();
        }
    }
}
