<?php

declare(strict_types=1);

namespace App\Core\Admin;

use App\Core\Actor;
use App\Core\Admin\Data\ApiKey;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\Data\Json;
use App\Core\Ids;

final readonly class AccountApi
{
    public function __construct(private CoreClient $core) {}

    /** @return list<ApiKey> */
    public function apiKeys(Actor $actor): array
    {
        $response = $this->core->get('/account/api-keys', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return ApiKey::listFrom(Json::list($response->json, 'items'));
    }

    public function createApiKey(Actor $actor, string $name): CoreResponse
    {
        return $this->core->post('/account/api-keys', ['name' => $name], $actor);
    }

    public function revokeApiKey(Actor $actor, string $id): CoreResponse
    {
        return $this->core->post('/account/api-keys/'.Ids::uuid($id).'/revoke', [], $actor);
    }

    public function deletePaste(Actor $actor, string $id): CoreResponse
    {
        return $this->core->post('/pastes/'.Ids::paste($id).'/delete', ['delete_token' => null], $actor);
    }

    public function erase(Actor $actor, int $batch): CoreResponse
    {
        return $this->core->post('/account/erase', ['batch' => max(1, min(2000, $batch))], $actor);
    }

    public function verifyPow(Actor $actor, string $challenge, string $nonce): CoreResponse
    {
        return $this->core->post('/pow/verify', ['scope' => 'register', 'challenge' => $challenge, 'nonce' => $nonce], $actor);
    }
}
