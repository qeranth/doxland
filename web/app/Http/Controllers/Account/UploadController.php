<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Core\Actor;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PhotoSet;
use App\Core\MediaApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\RequireMessages;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

final class UploadController extends Controller
{
    public const MAX_BODY_BYTES = 1024;

    public const MAX_DECLARED = 67_108_864;

    public const MAX_PUBLIC = 20_971_520;

    public const FIELDS = ['purpose', 'mode', 'declared_bytes', 'att_id', 'variant', 'orientation'];

    public const TOKEN = '/\A[A-Za-z0-9_-]{43}\z/';

    public const PHOTO_VARIANTS = [1, 2, 3, 4];

    public const AVATAR_VARIANTS = [1, 3];

    public function __construct(
        private readonly MediaApi $media,
        private readonly Metrics $metrics,
    ) {}

    public function start(Request $request): JsonResponse
    {
        $body = JsonBody::object($request, self::MAX_BODY_BYTES, 2);
        $input = $body === null ? null : self::input($body);
        if ($input === null) {
            $this->count('start', 'invalid');

            return JsonErrors::code(422, 'invalid');
        }
        if ($input['purpose'] !== 'paste_photo' && ! RequireMessages::on()) {
            $this->count('start', 'messages_off');

            return JsonErrors::code(503, RequireMessages::CODE, RequireMessages::RETRY_AFTER);
        }
        if ($input['mode'] === 'public' && ! self::publicPhotos()) {
            $this->count('start', 'public_off');

            return JsonErrors::code(403, 'public_photos_off');
        }
        $response = $this->media->start(Actor::fromRequest($request), $input);
        if ($response->status !== 201) {
            $this->count('start', 'refused');

            return JsonErrors::of($response);
        }
        $json = $response->json;
        Json::exact($json, ['id', 'token', 'chunk', 'expires_at'], 'upload');
        $answer = [
            'id' => Json::string($json, 'id', Json::UUID),
            'token' => Json::string($json, 'token', self::TOKEN),
            'chunk' => Json::int($json, 'chunk', 65_536, 1_048_576),
            'expires_at' => Json::time($json, 'expires_at')->utc()->format('Y-m-d\TH:i:s\Z'),
        ];
        if (! Json::time($json, 'expires_at')->isFuture()) {
            throw CoreUnavailable::malformed('expires_at');
        }
        Secrets::carry($request, 'upload_token');
        $this->count('start', 'started');

        return response()->json($answer, 201, ['Cache-Control' => 'no-store, private']);
    }

    public function discard(Request $request, string $id): JsonResponse
    {
        $response = $this->media->discard(Actor::fromRequest($request), $id);
        if (! $response->ok()) {
            $this->count('discard', 'refused');

            return JsonErrors::of($response);
        }
        $this->count('discard', 'discarded');

        return response()->json([], 200, ['Cache-Control' => 'no-store, private']);
    }

    /**
     * @param  array<string, mixed>  $body
     * @return array{purpose: 'paste_photo'|'message_photo'|'group_photo'|'group_avatar', mode: 'e2e'|'public', declared_bytes: int, att_id?: string, variant?: int, orientation?: int}|null
     */
    public static function input(array $body): ?array
    {
        if (! JsonBody::only($body, self::FIELDS)) {
            return null;
        }
        $purpose = match ($body['purpose'] ?? null) {
            'paste_photo' => 'paste_photo',
            'message_photo' => 'message_photo',
            'group_photo' => 'group_photo',
            'group_avatar' => 'group_avatar',
            default => null,
        };
        $mode = match ($body['mode'] ?? null) {
            'e2e' => 'e2e',
            'public' => 'public',
            default => null,
        };
        $bytes = $body['declared_bytes'] ?? null;
        if ($purpose === null || $mode === null || ! is_int($bytes) || $bytes < 1 || $bytes > ($mode === 'public' ? self::MAX_PUBLIC : self::MAX_DECLARED)) {
            return null;
        }
        $att = $body['att_id'] ?? null;
        $variant = $body['variant'] ?? null;
        $orientation = $body['orientation'] ?? null;
        if ($mode === 'e2e') {
            if (! is_string($att) || preg_match(PhotoSet::ATT, $att) !== 1 || ! is_int($variant) || ! in_array($variant, $purpose === 'group_avatar' ? self::AVATAR_VARIANTS : self::PHOTO_VARIANTS, true)
                || array_key_exists('orientation', $body)) {
                return null;
            }

            return ['purpose' => $purpose, 'mode' => 'e2e', 'declared_bytes' => $bytes, 'att_id' => $att, 'variant' => $variant];
        }
        if ($purpose !== 'paste_photo' || ! is_int($orientation) || $orientation < 1 || $orientation > 8
            || array_key_exists('att_id', $body) || array_key_exists('variant', $body)) {
            return null;
        }

        return ['purpose' => 'paste_photo', 'mode' => 'public', 'declared_bytes' => $bytes, 'orientation' => $orientation];
    }

    public static function publicPhotos(): bool
    {
        return config('doxland.public_photos') === 'on';
    }

    private function count(string $action, string $result): void
    {
        $this->metrics->increment('doxland_web_photos_total', ['action' => $action, 'result' => $result]);
    }
}
