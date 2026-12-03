<?php

declare(strict_types=1);

namespace App\Api;

use App\Seal\Tags;
use App\Support\ValkeyHealth;
use Illuminate\Cache\RateLimiter;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Throwable;

final readonly class RateClasses
{
    public const CLASSES = [
        'web_read' => [300, 60],
        'web_write' => [60, 60],
        'sign_in' => [20, 300],
        'reauth' => [10, 600],
        'two_factor' => [10, 300],
        'prefs' => [60, 60],
        'events_token' => [30, 60],
        'orders' => [20, 3600],
        'staff' => [600, 60],
    ];

    public function __construct(
        private RateLimiter $limiter,
        private Tags $tags,
        private ValkeyHealth $valkey,
    ) {}

    /** @return array{policy: string, state: string, left: int, reset: int} */
    public function hit(string $class, Request $request): array
    {
        $limits = self::CLASSES[$class] ?? throw new InvalidArgumentException('Unknown rate class.');
        [$quota, $window] = $limits;
        $user = $request->user();
        $subject = $user !== null && is_string($user->getAuthIdentifier()) ? 'u:'.$user->getAuthIdentifier() : 'ip:'.(string) $request->ip();
        $key = 'api:'.$class.':'.$this->tags->throttleKey('api_'.$class, $subject);
        if (! $this->valkey->available()) {
            return self::state($class, $quota, $window, $quota, $window);
        }
        try {
            $count = $this->limiter->hit($key, $window);
            $reset = max(1, min($window, $this->limiter->availableIn($key)));
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return self::state($class, $quota, $window, $quota, $window);
        }
        if ($count > $quota) {
            $state = self::state($class, $quota, $window, 0, $reset);

            throw new ApiError(429, 'rate_limited', [], null, $reset, [
                'Retry-After' => (string) $reset,
                'RateLimit-Policy' => $state['policy'],
                'RateLimit' => $state['state'],
            ]);
        }

        return self::state($class, $quota, $window, $quota - $count, $reset);
    }

    /** @return array{policy: string, state: string, left: int, reset: int} */
    public static function state(string $class, int $quota, int $window, int $left, int $reset): array
    {
        return [
            'policy' => '"'.$class.'";q='.$quota.';w='.$window,
            'state' => '"'.$class.'";r='.max(0, $left).';t='.max(0, $reset),
            'left' => max(0, $left),
            'reset' => max(0, $reset),
        ];
    }
}
