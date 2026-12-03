<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\Data\Json;
use App\Core\Data\Viewer;
use App\Core\MediaApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

final class VaultEntryController extends Controller
{
    public const MAX_BODY_BYTES = 1024;

    public function __construct(
        private readonly MediaApi $media,
        private readonly Metrics $metrics,
    ) {}

    public function __invoke(Request $request, string $id): JsonResponse
    {
        $body = JsonBody::object($request, self::MAX_BODY_BYTES, 2);
        $entry = $body['entry'] ?? null;
        $version = $body['version'] ?? null;
        if ($body === null || ! JsonBody::only($body, ['entry', 'version']) || ! is_string($entry) || preg_match(Viewer::VAULT_ENTRY, $entry) !== 1
            || ! is_int($version) || $version < 0 || $version >= Viewer::MAX_VERSION) {
            $this->count('invalid');

            return JsonErrors::code(422, 'invalid');
        }
        $response = $this->media->storeVaultEntry(Actor::fromRequest($request), $id, $entry, $version + 1);
        if (! $response->ok()) {
            $this->count($response->errorCode() === 'version_conflict' ? 'conflict' : 'refused');

            return JsonErrors::of($response);
        }
        $stored = Json::int($response->json, 'version', 1, Viewer::MAX_VERSION);
        if ($stored !== $version + 1) {
            $this->count('refused');

            return JsonErrors::code(409, 'version_conflict');
        }
        $this->count('stored');

        return response()->json(['version' => $stored], 200, ['Cache-Control' => 'no-store, private']);
    }

    private function count(string $result): void
    {
        $this->metrics->increment('doxland_web_social_total', ['action' => 'vault_entry', 'result' => $result]);
    }
}
