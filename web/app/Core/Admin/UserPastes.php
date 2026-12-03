<?php

declare(strict_types=1);

namespace App\Core\Admin;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Ids;

final readonly class UserPastes
{
    public const PAGE_SIZE = 50;

    public function __construct(private CoreClient $core) {}

    /** @return Page<PasteMeta> */
    public function page(Actor $actor, string $userId, ?string $after, int $limit = self::PAGE_SIZE): Page
    {
        $query = ['limit' => $limit] + ($after === null ? [] : ['after' => $after]);
        $response = $this->core->get('/users/'.Ids::uuid($userId).'/pastes', $query, $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, PasteMeta::listFrom(...));
    }
}
