<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Admin\Moderation;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PhotoReview;
use InvalidArgumentException;

final readonly class MediaApi
{
    public const PAGE = 30;

    public const DECISIONS = ['approve', 'remove'];

    public function __construct(private CoreClient $core) {}

    /** @param array{purpose: string, mode: string, declared_bytes: int, att_id?: string, variant?: int, orientation?: int} $body */
    public function start(Actor $actor, array $body): CoreResponse
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Only accounts start uploads.');
        }

        return $this->core->post('/uploads', $body, $actor);
    }

    public function discard(Actor $actor, string $id): CoreResponse
    {
        return $this->core->post('/uploads/'.Ids::uuid($id).'/discard', [], $actor);
    }

    public function held(Actor $actor, string $pasteId, int $position, string $variant): CoreImage
    {
        return $this->core->image('/pastes/'.Ids::paste($pasteId).'/photos/'.Ids::position($position).'/'.Ids::variant($variant), $actor);
    }

    public function staffImage(Actor $actor, string $pasteId, int $position, string $variant): CoreImage
    {
        if (! $actor->isStaff()) {
            throw new InvalidArgumentException('Staff only.');
        }

        return $this->core->image('/pastes/'.Ids::paste($pasteId).'/photos/'.Ids::position($position).'/'.Ids::variant($variant), $actor);
    }

    /** @return Page<PhotoReview> */
    public function queue(Actor $actor, ?string $cursor): Page
    {
        $response = $this->core->get('/mod/photos', Ids::page($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, PhotoReview::listFrom(...));
    }

    public function review(Actor $actor, string $pasteId, int $position): PhotoReview
    {
        $response = $this->core->get('/mod/photos/'.Ids::paste($pasteId).'/'.Ids::position($position), [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $review = PhotoReview::fromArray($response->json);
        if ($review->paste->id !== $pasteId || $review->position !== $position) {
            throw CoreUnavailable::malformed('photo_review');
        }

        return $review;
    }

    public function decide(Actor $actor, string $pasteId, int $position, string $decision, string $reason): CoreResponse
    {
        if (! in_array($decision, self::DECISIONS, true) || ! $actor->isStaff()) {
            throw new InvalidArgumentException('Unknown photo decision.');
        }

        return $this->core->post('/mod/photos/'.Ids::paste($pasteId).'/'.Ids::position($position).'/'.$decision, ['reason' => Moderation::reason($reason)], $actor);
    }

    /** @return array{photos: int, slots: int}|null */
    public function allowance(Actor $actor): ?array
    {
        $response = $this->core->get('/uploads/allowance', [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return [
            'photos' => Json::int($response->json, 'photos_left', 0, 100_000),
            'slots' => Json::int($response->json, 'slots_left', 0, 100_000),
        ];
    }

    public function storeVaultEntry(Actor $actor, string $pasteId, string $entry, int $version): CoreResponse
    {
        return $this->core->put('/pastes/'.Ids::paste($pasteId).'/vault-entry', ['entry' => $entry, 'version' => $version], $actor);
    }
}
