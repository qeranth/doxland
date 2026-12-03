<?php

declare(strict_types=1);

namespace App\Api\Middleware;

use App\Api\ApiError;
use App\Api\Errors;
use App\Api\Operation;
use App\Api\OperationTable;
use App\Api\RateClasses;
use App\Auth\Authenticator;
use App\Auth\TwoFactor;
use App\Models\User;
use App\Support\Clock;
use App\Support\Metrics;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Symfony\Component\HttpFoundation\Response;

final readonly class Authorize
{
    public const OPERATION = 'doxland.api_operation';

    public const PARAMS = 'doxland.api_params';

    public const GATEWAY = 'api.gateway';

    public function __construct(
        private OperationTable $operations,
        private RateClasses $rates,
        private TwoFactor $twoFactor,
        private Metrics $metrics,
    ) {}

    public static function operation(Request $request): Operation
    {
        $operation = $request->attributes->get(self::OPERATION);
        if (! $operation instanceof Operation) {
            throw ApiError::notFound();
        }

        return $operation;
    }

    /** @return array<string, string> */
    public static function params(Request $request): array
    {
        $params = $request->attributes->get(self::PARAMS);
        $out = [];
        foreach (is_array($params) ? $params : [] as $name => $value) {
            if (is_string($name) && is_string($value)) {
                $out[$name] = $value;
            }
        }

        return $out;
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $started = Clock::now();
        $operation = $this->resolve($request);
        $user = $request->user();
        $principal = $user instanceof User ? 'session' : 'anon';
        try {
            $state = $this->admit($request, $operation, $user);
            $response = $next($request);
        } catch (ApiError $error) {
            $state = null;
            $response = Errors::of($error);
        }
        if ($state !== null && ! $response->headers->has('RateLimit')) {
            $response->headers->set('RateLimit-Policy', $state['policy']);
            $response->headers->set('RateLimit', $state['state']);
        }
        $status = $response->getStatusCode();
        $this->metrics->increment('doxland_api_requests_total', [
            'owner' => $operation->owner,
            'operation' => $operation->metricName(),
            'principal' => $principal,
            'status_class' => intdiv($status, 100).'xx',
        ]);
        $this->metrics->observe('doxland_api_request_seconds', ['owner' => $operation->owner, 'operation' => $operation->metricName()], Clock::now() - $started);
        if ($operation->deprecated) {
            $this->metrics->increment('doxland_api_deprecated_total', ['operation' => $operation->metricName()]);
        }

        return $response;
    }

    private function resolve(Request $request): Operation
    {
        $route = $request->route();
        $name = $route instanceof Route ? $route->getName() : null;
        if ($name === self::GATEWAY) {
            $match = $this->operations->match($request->getMethod(), $request->getPathInfo(), 'core');
            if ($match === null) {
                $methods = $this->operations->methods($request->getPathInfo());

                throw $methods === [] ? ApiError::notFound() : ApiError::methodNotAllowed($methods);
            }
            [$operation, $params] = $match;
        } else {
            $operation = is_string($name) && str_starts_with($name, 'api.') ? $this->operations->get(mb_substr($name, 4)) : null;
            if ($operation === null || $operation->owner !== 'web') {
                throw ApiError::notFound();
            }
            $params = [];
            foreach ($operation->params as $param => $pattern) {
                $value = $route instanceof Route ? $route->parameter($param) : null;
                if (! is_string($value) || preg_match('#'.str_replace('#', '\#', $pattern).'#D', $value) !== 1) {
                    throw ApiError::notFound();
                }
                $params[$param] = $value;
            }
        }
        $request->attributes->set(self::OPERATION, $operation);
        $request->attributes->set(self::PARAMS, $params);

        return $operation;
    }

    /** @return array{policy: string, state: string, left: int, reset: int}|null */
    private function admit(Request $request, Operation $operation, mixed $user): ?array
    {
        Boundary::bodyLimit($operation, $request);
        if ($user instanceof User) {
            if (! $operation->allows('session')) {
                throw ApiError::forbidden();
            }
        } elseif (! $operation->allows('anon')) {
            throw ApiError::unauthorized();
        }
        if ($operation->role !== null) {
            if (! $user instanceof User || $user->isBanned() || ! ($operation->role === 'admin' ? $user->isAdmin() : $user->isStaff())) {
                throw ApiError::forbidden();
            }
            if (! $this->twoFactor->isOn($user) || ! Authenticator::hasSecondFactor($request)) {
                throw ApiError::forbidden('step_up_required', 'two_factor');
            }
        }
        if ($user instanceof User && $operation->stepUp === 'reauth' && ! Authenticator::isReauthFresh($request)) {
            throw ApiError::forbidden('step_up_required', 'reauth');
        }
        if ($user instanceof User && $operation->stepUp === 'two_factor' && ! Authenticator::hasSecondFactor($request)) {
            throw ApiError::forbidden('step_up_required', 'two_factor');
        }
        if ($operation->owner !== 'web') {
            return null;
        }

        return $this->rates->hit($operation->rateClass, $request);
    }
}
