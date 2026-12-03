<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Http\Notices;
use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final readonly class GuestNotices
{
    public function __construct(private Config $config) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $notice = Notices::read($request);
        if ($notice !== null && $request->hasSession() && ($request->isMethod('GET') || $request->isMethod('HEAD'))) {
            $request->session()->now('notice', $notice);
        }
        $response = $next($request);
        Notices::attach($request, $response, (bool) $this->config->get('session.secure'));

        return $response;
    }
}
