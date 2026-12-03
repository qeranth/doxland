<?php

declare(strict_types=1);

namespace App\Api;

use App\Api\Middleware\Authorize;
use App\Api\Middleware\Boundary;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use InvalidArgumentException;

final readonly class Gateway
{
    public const PASSED_REQUEST_HEADERS = ['Idempotency-Key', 'If-None-Match', 'If-Match'];

    public const MAX_HEADER_BYTES = 1024;

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
    ) {}

    public function __invoke(Request $request): Response
    {
        $operation = Authorize::operation($request);
        if ($operation->owner !== 'core') {
            throw ApiError::notFound();
        }
        $path = OperationTable::build($operation, Authorize::params($request));
        $body = $operation->body ? $request->getContent() : '';
        if (! $operation->body && $request->getContent() !== '') {
            throw ApiError::badRequest();
        }
        $headers = [];
        foreach (self::PASSED_REQUEST_HEADERS as $name) {
            $value = $request->headers->get($name);
            if ($value === null) {
                continue;
            }
            if (mb_strlen($value, '8bit') > self::MAX_HEADER_BYTES || preg_match('/[\x00-\x1F\x7F]/', $value) === 1) {
                throw ApiError::badRequest();
            }
            $headers[$name] = $value;
        }
        try {
            $answer = $this->core->forward(
                $operation->method === 'HEAD' ? 'GET' : $operation->method,
                '/api'.mb_substr($path, mb_strlen(Errors::PREFIX)),
                self::query(Boundary::queryString($request)),
                $body,
                Actor::fromRequest($request),
                $headers,
            );
        } catch (InvalidArgumentException) {
            $this->metrics->increment('doxland_web_gateway_total', ['outcome' => 'refused']);

            throw ApiError::badRequest();
        }
        $this->metrics->increment('doxland_web_gateway_total', ['outcome' => $answer->status < 400 ? 'forwarded' : 'refused_by_core']);
        $response = new Response($request->isMethod('HEAD') ? '' : $answer->body, $answer->status);
        foreach ($answer->headers as $name => $value) {
            $response->headers->set($name, $value);
        }
        if ($operation->secret) {
            $response->headers->set('Cache-Control', Respond::SECRET);
            $response->headers->remove('ETag');
            $response->headers->set(Secrets::HEADER, 'no');
        }

        return $response;
    }

    public static function query(string $raw): string
    {
        if ($raw === '') {
            return '';
        }
        $parts = [];
        foreach (explode('&', $raw) as $pair) {
            [$name, $value] = array_pad(explode('=', $pair, 2), 2, '');
            $name = rawurldecode($name);
            $value = rawurldecode(str_replace('+', '%20', $value));
            if (preg_match('/\A[a-z][a-z0-9_]{0,31}\z/', $name) !== 1 || ! mb_check_encoding($value, 'UTF-8')) {
                throw ApiError::badRequest();
            }
            $parts[] = $name.'='.rawurlencode($value);
        }

        return implode('&', $parts);
    }
}
