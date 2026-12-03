<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpKernel\Exception\HttpException;

final readonly class RequireMessages
{
    public const RETRY_AFTER = 3600;

    public const CODE = 'messages_off';

    public function __construct(private Metrics $metrics) {}

    public static function on(): bool
    {
        return config('doxland.messages') === 'on';
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if (self::on()) {
            return $next($request);
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'switch', 'result' => 'off']);
        $headers = ['Retry-After' => (string) self::RETRY_AFTER];
        if ($request->expectsJson() || str_starts_with($request->getPathInfo(), '/j/')) {
            return JsonErrors::code(503, self::CODE, self::RETRY_AFTER);
        }

        return response()->view('errors.503', ['exception' => new HttpException(503, self::CODE, null, $headers), 'errorCode' => self::CODE], 503, $headers);
    }
}
