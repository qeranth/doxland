<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountKeys;
use App\Auth\CurrentUser;
use App\Http\Controllers\Controller;
use App\Seal\Tags;
use App\Support\Http\JsonErrors;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\RateLimiter;

final class KeyringController extends Controller
{
    public const PER_MINUTE = 30;

    public function __construct(
        private readonly AccountKeys $keys,
        private readonly Metrics $metrics,
        private readonly Tags $tags,
    ) {}

    public function wrap(Request $request): JsonResponse
    {
        if ($request->headers->get('Sec-Fetch-Site') !== 'same-origin' || $request->headers->has('X-Doxland-Nav')) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'keyring_wrap', 'result' => 'refused']);

            return JsonErrors::code(403, 'forbidden');
        }
        $user = CurrentUser::of($request);
        $key = 'keyring-wrap:'.$this->tags->throttleKey('keyring_wrap', $user->id);
        if (RateLimiter::hit($key, 60) > self::PER_MINUTE) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'keyring_wrap', 'result' => 'limited']);

            return JsonErrors::code(429, 'rate_limited', max(1, RateLimiter::availableIn($key)));
        }
        $wrap = $this->keys->wrapOf($user);
        Secrets::carry($request, 'vault_wrap');
        $this->metrics->increment('doxland_web_social_total', ['action' => 'keyring_wrap', 'result' => $wrap === null ? 'none' : 'sent']);

        return response()->json(['wrap' => $wrap], 200, ['Cache-Control' => 'no-store, private']);
    }
}
