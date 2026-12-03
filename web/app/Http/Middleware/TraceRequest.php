<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Clock;
use App\Support\Deadline;
use App\Support\Metrics;
use App\Support\Tracing\SpanQueue;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Support\Facades\Log;
use Symfony\Component\HttpFoundation\Response;
use Throwable;

final class TraceRequest
{
    public const TRUSTED_PEER = '127.0.0.1';

    public const STARTED = 'doxland.started';

    public function __construct(
        private readonly TraceContext $trace,
        private readonly Deadline $deadline,
        private readonly Spans $spans,
        private readonly SpanQueue $queue,
        private readonly Config $config,
        private readonly Metrics $metrics,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $request->attributes->set(self::STARTED, Clock::now());
        $trusted = $request->server('REMOTE_ADDR') === self::TRUSTED_PEER;
        $ratio = $this->config->get('doxland.tracing.sample_ratio', 0.0);
        $this->trace->begin(
            self::single($request, 'traceparent'),
            self::single($request, 'tracestate'),
            $trusted,
            is_float($ratio) || is_int($ratio) ? (float) $ratio : 0.0,
        );
        $this->deadline->begin(self::single($request, Deadline::HEADER), $trusted);
        Log::shareContext($this->trace->logContext());

        return $next($request);
    }

    public function terminate(Request $request, Response $response): void
    {
        if (! $this->spans->enabled()) {
            return;
        }
        $route = $request->route();
        $template = $route instanceof Route ? '/'.ltrim($route->uri(), '/') : 'unmatched';
        $status = $response->getStatusCode();
        $started = $request->attributes->get(self::STARTED);
        $this->spans->record(
            $this->trace->spanId(),
            $this->trace->parentSpanId(),
            $request->getMethod().' '.$template,
            Spans::SERVER,
            is_float($started) ? $started : Clock::now(),
            Clock::now(),
            [
                'http.request.method' => $request->getMethod(),
                'http.route' => $template,
                'http.response.status_code' => $status,
                'doxland.actor' => $this->actor($request),
            ],
            $status >= 500,
        );
        $this->queue->push($this->spans->drain(), $this->spans->dropped());
    }

    private static function single(Request $request, string $name): ?string
    {
        $values = $request->headers->all(mb_strtolower($name));
        if (count($values) !== 1 || ! is_string($values[0])) {
            return null;
        }

        return $values[0];
    }

    private function actor(Request $request): string
    {
        try {
            $user = $request->hasSession() ? $request->user() : null;
        } catch (Throwable $exception) {
            $this->metrics->degraded('database', 'trace_actor', $exception);

            return 'anon';
        }

        return $user === null ? 'anon' : 'user';
    }
}
