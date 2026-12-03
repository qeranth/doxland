<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Models\User;
use App\Support\I18n\Locales;
use Closure;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class ApplyUserLocale
{
    public function __construct(
        private readonly Application $app,
        private readonly Locales $locales,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if ($request->attributes->get(ResolveLocale::SOURCE) !== ResolveLocale::SOURCE_COOKIE) {
            $user = $request->user();
            $preferred = $user instanceof User ? $this->locales->find($user->locale) : null;
            if ($preferred !== null) {
                $this->app->setLocale($preferred->code);
            }
        }

        return $next($request);
    }
}
