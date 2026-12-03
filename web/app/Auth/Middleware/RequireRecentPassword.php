<?php

declare(strict_types=1);

namespace App\Auth\Middleware;

use App\Auth\Authenticator;
use App\Auth\ReturnPath;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class RequireRecentPassword
{
    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if (Authenticator::isReauthFresh($request)) {
            return $next($request);
        }
        $intended = $request->isMethod('GET') || $request->isMethod('HEAD')
            ? ReturnPath::sanitise($request->getPathInfo())
            : ReturnPath::fromUrl(url()->previous(), $request->getSchemeAndHttpHost());
        $request->session()->put(Authenticator::INTENDED, $intended);

        return redirect()->route('account.reauth', [], 303);
    }
}
