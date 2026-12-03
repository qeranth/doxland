<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Nav\Nav;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class ClassifyPage
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        Nav::classify($request, Nav::floor($request));

        return $next($request);
    }
}
