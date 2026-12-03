<?php

declare(strict_types=1);

namespace App\Api;

use App\Core\CoreUnavailable;
use App\Keyd\KeydUnavailable;
use App\Support\DatabaseUnavailable;
use App\Support\Internal\ServiceUnavailable;
use App\Support\RequestId;
use Illuminate\Auth\AuthenticationException;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Session\TokenMismatchException;
use Illuminate\Support\Facades\Log;
use Predis\PredisException;
use Symfony\Component\HttpKernel\Exception\HttpExceptionInterface;
use Symfony\Component\HttpKernel\Exception\MethodNotAllowedHttpException;
use Throwable;

final class Errors
{
    public const PREFIX = '/api/v1';

    public const MESSAGES = [
        'bad_request' => 'The request is malformed.',
        'invalid_cursor' => 'The cursor is invalid or expired.',
        'invalid_idempotency_key' => 'The idempotency key is malformed.',
        'credentials_conflict' => 'The request carries more than one credential.',
        'unauthorized' => 'Authentication is required.',
        'forbidden' => 'The request is not allowed.',
        'session_required' => 'This operation needs a signed-in session.',
        'step_up_required' => 'This operation needs a fresh confirmation.',
        'csrf_invalid' => 'The request failed the cross-site check.',
        'password_required' => 'The password is required.',
        'not_found' => 'The resource does not exist.',
        'method_not_allowed' => 'The method is not allowed here.',
        'idempotency_in_progress' => 'A request with this idempotency key is still running.',
        'gone' => 'The resource is gone.',
        'precondition_failed' => 'The resource changed since it was read.',
        'payload_too_large' => 'The request body is too large.',
        'unsupported_media_type' => 'The request body must be JSON.',
        'validation_failed' => 'The request is invalid.',
        'idempotency_key_mismatch' => 'The idempotency key was used with another request.',
        'precondition_required' => 'This operation needs If-Match.',
        'rate_limited' => 'Too many requests.',
        'idempotency_quota' => 'Too many idempotency keys are in use.',
        'internal' => 'The server could not complete the request.',
        'service_unavailable' => 'The service is unavailable.',
        'gateway_timeout' => 'The service did not answer in time.',
    ];

    public static function isApi(Request $request): bool
    {
        $path = $request->getPathInfo();

        return $path === self::PREFIX || str_starts_with($path, self::PREFIX.'/');
    }

    public static function message(string $code, int $status): string
    {
        return self::MESSAGES[$code] ?? match (true) {
            $status === 409 => 'The request conflicts with the current state.',
            $status === 403 => self::MESSAGES['forbidden'],
            $status === 404 => self::MESSAGES['not_found'],
            $status === 422 => self::MESSAGES['validation_failed'],
            $status === 429 => self::MESSAGES['rate_limited'],
            $status >= 500 => self::MESSAGES['service_unavailable'],
            default => self::MESSAGES['bad_request'],
        };
    }

    public static function of(ApiError $error): JsonResponse
    {
        $body = ['code' => $error->errorCode, 'message' => self::message($error->errorCode, $error->status)];
        if ($error->fields !== []) {
            $body['fields'] = $error->fields;
        }
        if ($error->reason !== null) {
            $body['reason'] = $error->reason;
        }
        if ($error->retryAfter !== null) {
            $body['retry_after'] = $error->retryAfter;
        }
        $body['request_id'] = app(RequestId::class)->value();

        return Respond::json(['error' => $body], $error->status, $error->headers);
    }

    /**
     * @param  array<string, mixed>  $error
     * @param  array<string, string>  $headers
     */
    public static function passed(int $status, array $error, array $headers = []): JsonResponse
    {
        $error['request_id'] = app(RequestId::class)->value();

        return Respond::json(['error' => $error], $status, $headers);
    }

    public static function from(Throwable $exception): JsonResponse
    {
        return self::of(self::classify($exception));
    }

    public static function classify(Throwable $exception): ApiError
    {
        if ($exception instanceof ApiError) {
            return $exception;
        }
        if ($exception instanceof TokenMismatchException) {
            return ApiError::forbidden('csrf_invalid');
        }
        if ($exception instanceof AuthenticationException) {
            return ApiError::unauthorized();
        }
        if ($exception instanceof CoreUnavailable) {
            return ApiError::unavailable($exception->retryAfter);
        }
        if ($exception instanceof KeydUnavailable) {
            return ApiError::unavailable(KeydUnavailable::RETRY_AFTER, $exception->isSealed() ? 'sealed' : null);
        }
        if ($exception instanceof ServiceUnavailable) {
            return ApiError::unavailable($exception->retryAfter);
        }
        if ($exception instanceof PredisException) {
            return ApiError::unavailable(5);
        }
        if (DatabaseUnavailable::matches($exception)) {
            return ApiError::unavailable(DatabaseUnavailable::RETRY_AFTER);
        }
        if ($exception instanceof MethodNotAllowedHttpException) {
            $allow = $exception->getHeaders()['Allow'] ?? '';

            return ApiError::methodNotAllowed(array_values(array_filter(array_map('trim', explode(',', is_string($allow) ? $allow : '')), static fn (string $m): bool => $m !== '' && $m !== 'OPTIONS')));
        }
        if ($exception instanceof HttpExceptionInterface) {
            $status = $exception->getStatusCode();

            return match ($status) {
                400 => ApiError::badRequest(),
                401 => ApiError::unauthorized(),
                403 => ApiError::forbidden(),
                404 => ApiError::notFound(),
                405 => ApiError::methodNotAllowed([]),
                410 => new ApiError(410, 'gone'),
                413 => ApiError::tooLarge(),
                415 => ApiError::unsupportedType(),
                419 => ApiError::forbidden('csrf_invalid'),
                429 => ApiError::rateLimited(60),
                503 => ApiError::unavailable(5),
                default => $status >= 500 ? new ApiError(500, 'internal') : ApiError::badRequest(),
            };
        }
        Log::error('api internal error', ['kind' => 'api_internal', 'error_kind' => $exception::class]);

        return new ApiError(500, 'internal');
    }
}
