<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Models\User;
use App\Support\Metrics;
use App\Support\Phases;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Support\Facades\Log;
use Symfony\Component\HttpFoundation\Response;
use Throwable;

final readonly class LogRequest
{
    public function __construct(private Metrics $metrics, private Phases $phases) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $this->metrics->defer();

        return $next($request);
    }

    public function terminate(Request $request, Response $response): void
    {
        $route = $request->route();
        $template = $route instanceof Route ? '/'.ltrim($route->uri(), '/') : 'unmatched';
        $started = $request->server('REQUEST_TIME_FLOAT');
        $context = [
            'method' => $request->getMethod(),
            'route' => $template,
            'status' => $response->getStatusCode(),
            'duration_ms' => is_float($started) ? max(0, (int) round((microtime(true) - $started) * 1000)) : 0,
            'actor' => 'anon',
            ...$this->phases->milliseconds(),
        ];
        foreach ($this->phases->seconds() as $phase => $seconds) {
            $this->metrics->observe('doxland_web_request_phase_seconds', ['phase' => $phase], $seconds);
        }

        try {
            $user = $request->user();
        } catch (Throwable $exception) {
            $this->metrics->degraded('database', 'log_actor', $exception);
            $user = null;
        }
        if ($user instanceof User) {
            $context['actor'] = $user->isStaff() ? 'staff' : 'user';
        }

        $status = $response->getStatusCode();
        if ($status >= 500) {
            Log::error('request', $context);

            return;
        }
        Log::info('request', $context);
    }
}
