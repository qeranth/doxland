<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\ApiError;
use App\Api\Body;
use App\Api\Errors;
use App\Api\Respond;
use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\TwoFactor;
use App\Core\Actor;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\EventsApi;
use App\Models\User;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

final readonly class EventsController
{
    public function __construct(
        private EventsApi $events,
        private TwoFactor $twoFactor,
    ) {}

    private function staffSession(Request $request, mixed $user): bool
    {
        return $user instanceof User && ! $user->isBanned() && $user->isStaff()
            && $this->twoFactor->isOn($user) && Authenticator::hasSecondFactor($request);
    }

    public function token(Request $request): JsonResponse
    {
        if (! EventsApi::on()) {
            throw ApiError::notFound();
        }
        $body = Body::object($request, ['topics']);
        $topics = Body::strings($body, 'topics', EventsApi::MAX_TOPICS, 64);
        $pastes = 0;
        $devices = 0;
        foreach ($topics as $topic) {
            if (preg_match(EventsApi::TOPIC, $topic) !== 1) {
                throw ApiError::field('topics', 'invalid');
            }
            $pastes += str_starts_with($topic, 'paste:') ? 1 : 0;
            $devices += str_starts_with($topic, 'device:') ? 1 : 0;
        }
        if (count(array_unique($topics)) !== count($topics) || $pastes > EventsApi::MAX_PASTE_TOPICS || $devices > EventsApi::MAX_DEVICE_TOPICS) {
            throw ApiError::field('topics', 'invalid');
        }
        $user = $request->user();
        $member = $user instanceof User;
        foreach ($topics as $topic) {
            if (! $member && ($topic === 'me' || $topic === 'staff' || str_starts_with($topic, 'device:'))) {
                throw ApiError::forbidden('topic_forbidden');
            }
            if ($topic === 'staff' && ! $this->staffSession($request, $user)) {
                throw ApiError::forbidden('topic_forbidden');
            }
        }
        $minted = $this->events->mint(Actor::fromRequest($request), $member ? CurrentUser::sessionId($request) : null, $topics);
        if ($minted instanceof CoreResponse) {
            return self::refused($minted);
        }

        return Respond::secret($minted);
    }

    private static function refused(CoreResponse $response): JsonResponse
    {
        if (! in_array($response->status, [403, 404, 422, 429], true)) {
            throw CoreUnavailable::status($response->status);
        }
        $error = $response->json['error'] ?? null;
        $kept = [];
        foreach (is_array($error) ? ['code', 'fields', 'reason', 'retry_after'] : [] as $key) {
            if (is_array($error) && array_key_exists($key, $error)) {
                $kept[$key] = $error[$key];
            }
        }
        $kept['code'] = $response->errorCode() ?? 'forbidden';
        $kept['message'] = Errors::message($kept['code'], $response->status);
        $headers = $response->status === 429 ? ['Retry-After' => (string) max(1, $response->retryAfterHeader ?? 1)] : [];

        return Errors::passed($response->status, $kept, $headers);
    }
}
