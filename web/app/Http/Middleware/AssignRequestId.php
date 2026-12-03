<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\RequestId;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Log;
use Symfony\Component\HttpFoundation\Response;

final class AssignRequestId
{
    public function __construct(private readonly RequestId $requestId) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $incoming = $request->headers->get('X-Request-Id');
        $fromTrustedPeer = $request->server('REMOTE_ADDR') === '127.0.0.1';
        if ($fromTrustedPeer && is_string($incoming) && RequestId::isValid($incoming)) {
            $this->requestId->set($incoming);
        } else {
            $this->requestId->set(RequestId::generate());
        }
        Log::shareContext(['request_id' => $this->requestId->value()]);

        $response = $next($request);
        $response->headers->set('X-Request-Id', $this->requestId->value());

        return $response;
    }
}
