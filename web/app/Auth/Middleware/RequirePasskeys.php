<?php

declare(strict_types=1);

namespace App\Auth\Middleware;

use App\Auth\WebAuthn\RelyingParty;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class RequirePasskeys
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if (! RelyingParty::available()) {
            abort(404);
        }

        return $next($request);
    }
}
