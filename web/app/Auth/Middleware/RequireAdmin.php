<?php

declare(strict_types=1);

namespace App\Auth\Middleware;

use App\Models\User;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class RequireAdmin
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $user = $request->user();
        if (! $user instanceof User || ! $user->isAdmin() || $user->isBanned()) {
            abort(404);
        }

        return $next($request);
    }
}
