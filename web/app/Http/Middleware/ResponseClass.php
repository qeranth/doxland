<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use Closure;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Response;

final class ResponseClass
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next, string $class): Response
    {
        if ($class !== SecurityHeaders::CLASS_EMBED && $class !== SecurityHeaders::CLASS_FEED) {
            throw new InvalidArgumentException('Unknown response class.');
        }
        SecurityHeaders::markClass($request, $class);
        $response = $next($request);
        foreach ($response->headers->getCookies() as $cookie) {
            $response->headers->removeCookie($cookie->getName(), $cookie->getPath(), $cookie->getDomain());
        }
        $response->headers->remove('Set-Cookie');
        if (! $response->headers->has('Cache-Control') || $response->getStatusCode() >= 400) {
            $response->headers->set('Cache-Control', 'no-store, private');
        }

        return $response;
    }
}
