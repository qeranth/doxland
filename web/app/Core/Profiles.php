<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Profile;

final readonly class Profiles
{
    public function __construct(private CoreClient $core) {}

    public function profile(Actor $actor, string $userId): Profile
    {
        return Profile::fromArray($this->response($actor, $userId)->json);
    }

    public function response(Actor $actor, string $userId): CoreResponse
    {
        $response = $this->core->get('/users/'.Ids::uuid($userId).'/profile', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return $response;
    }

    public function setBio(Actor $actor, string $content): CoreResponse
    {
        return $this->core->put('/account/bio', ['content' => $content], $actor);
    }

    public function deleteBio(Actor $actor): CoreResponse
    {
        return $this->core->post('/account/bio/delete', [], $actor);
    }

    /** @param list<string> $pasteIds */
    public function setPins(Actor $actor, array $pasteIds): CoreResponse
    {
        return $this->core->put('/account/pins', ['paste_ids' => $pasteIds], $actor);
    }

    /** @return list<PasteMeta> */
    public static function pins(CoreResponse $response): array
    {
        return PasteMeta::listFrom(Json::list($response->json, 'pins'));
    }
}
