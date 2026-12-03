<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Clock;
use App\Support\Metrics;
use App\Support\PageId;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Symfony\Component\HttpFoundation\Response;

final readonly class TrackPageView
{
    public const NOT_PAGES = [
        'paste.download', 'paste.qr.svg', 'account.2fa.qr', 'inbox.count', 'account.telegram.state', 'ranks.order.status',
        'paste.photo.held', 'admin.photos.variant', 'uploads.start', 'uploads.discard', 'paste.vault', 'paste.embed',
        'account.keyring.wrap',
    ];

    public function __construct(
        private PageId $page,
        private Metrics $metrics,
    ) {}

    public static function isPage(Request $request): bool
    {
        if (! ($request->isMethod('GET') || $request->isMethod('HEAD'))) {
            return false;
        }
        $route = $request->route();
        $name = $route instanceof Route ? $route->getName() : null;

        return is_string($name) && ! str_starts_with($name, 'j.') && ! in_array($name, self::NOT_PAGES, true);
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if (! self::isPage($request)) {
            return $next($request);
        }
        $started = Clock::now();
        $this->page->start();
        try {
            $response = $next($request);
        } finally {
            $this->page->stop();
        }
        $route = $request->route();
        $name = $route instanceof Route ? (string) $route->getName() : '';
        if (preg_match('/\A[a-z0-9_.]{1,48}\z/', $name) === 1) {
            $this->metrics->observe('doxland_web_page_seconds', ['route' => $name], Clock::now() - $started);
        }

        return $response;
    }
}
