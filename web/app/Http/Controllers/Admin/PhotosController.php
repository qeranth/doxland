<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\Ids;
use App\Core\MediaApi;
use App\Support\Http\Images;
use App\Support\Metrics;
use App\Support\Refusals;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\View\View;

final class PhotosController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly MediaApi $media,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->media->queue($this->actor($request), $cursor);

        return $this->page('admin.photos.index', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('admin.photos.after', ['cursor' => $page->next]),
            'isFirst' => $cursor === null,
        ], $request);
    }

    public function show(Request $request, string $id, string $position): View
    {
        $photo = $this->media->review($this->actor($request), $id, Ids::position($position));

        return $this->page('admin.photos.show', [
            'photo' => $photo,
            'sources' => array_combine($photo->variants, array_map(
                static fn (string $variant): string => route('admin.photos.variant', ['id' => $photo->paste->id, 'position' => $photo->position, 'variant' => $variant], false),
                $photo->variants,
            )),
            'audit' => [],
        ], $request);
    }

    public function image(Request $request, string $id, string $position, string $variant): Response
    {
        $image = $this->media->staffImage($this->actor($request), $id, Ids::position($position), $variant);
        if (! $image->ok()) {
            throw CoreFailure::notFound();
        }

        return Images::respond($request, $image);
    }

    public function approve(Request $request, string $id, string $position): RedirectResponse
    {
        return $this->decide($request, $id, Ids::position($position), 'approve');
    }

    public function remove(Request $request, string $id, string $position): RedirectResponse
    {
        return $this->decide($request, $id, Ids::position($position), 'remove');
    }

    private function decide(Request $request, string $id, int $position, string $decision): RedirectResponse
    {
        $parameters = ['id' => Ids::paste($id), 'position' => (string) $position];
        $reason = $this->reason($request);
        if ($reason === null || ($decision === 'remove' && ! FormInput::confirmed($request))) {
            return $this->fail('admin.photos.show', $parameters, Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->media->decide($this->actor($request), $id, $position, $decision, $reason);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_photos_total', ['action' => $decision, 'result' => 'refused']);
            if ($response->status === 409) {
                return $this->fail('admin.photos.show', $parameters, Text::get('admin.errors.already_closed'));
            }
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->fail('admin.photos.show', $parameters, Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_photos_total', ['action' => $decision, 'result' => 'done']);
        $this->record($request, 'photo.'.$decision, 'photo', $id.'/'.$position, ['reason' => $reason]);

        return $this->done($request, 'admin.photos', [], Text::forCode('admin.actions.done.photo.', $decision, 'community.settings.saved'));
    }
}
