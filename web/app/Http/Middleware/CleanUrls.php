<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Api\Errors;
use Closure;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class CleanUrls
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $uri = $request->server('REQUEST_URI');
        $uri = is_string($uri) ? $uri : $request->getRequestUri();
        $path = $request->getPathInfo();
        $hasQuery = str_contains($uri, '?');

        $decoded = rawurldecode($path);
        if (str_starts_with($path, '//') || str_contains($path, '\\') || str_contains($decoded, '\\')
            || preg_match('/[\x00-\x20\x7F]/', $path) === 1 || preg_match('/[\x00-\x1F\x7F]/', $decoded) === 1) {
            abort(404);
        }

        $isRead = $request->isMethod('GET') || $request->isMethod('HEAD');
        if ($hasQuery && ! $isRead) {
            abort(400);
        }
        if (Errors::isApi($request)) {
            if ($path !== '/' && str_ends_with($path, '/')) {
                abort(404);
            }

            return $next($request);
        }

        $clean = $path === '/' ? '/' : rtrim($path, '/');
        if ($clean === '') {
            $clean = '/';
        }
        if ($isRead && ($hasQuery || $clean !== $path)) {
            if (str_starts_with($clean, '//')) {
                abort(404);
            }

            return new RedirectResponse($clean, 301);
        }

        return $next($request);
    }
}
