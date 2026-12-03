<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Collection;
use App\Core\Data\CollectionPage;
use App\Core\Data\Json;
use App\Http\Controllers\Public\CollectionController as PublicCollectionController;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class CollectionController extends AdminController
{
    public const ACTIONS = ['hide', 'restore', 'remove'];

    public function index(Request $request, ?string $status = null, ?string $cursor = null): View
    {
        $page = $this->moderation->collections($this->actor($request), $status === 'active' || $status === 'hidden' ? $status : null, $cursor);
        if ($status !== null) {
            foreach ($page->items as $collection) {
                if ($collection->status !== $status) {
                    throw CoreUnavailable::malformed('collection');
                }
            }
        }

        return $this->page('admin.collections.index', [
            'status' => $status,
            'collections' => $page->items,
            'statuses' => Collection::STATUSES,
            'next' => match (true) {
                $page->next === null => null,
                $status === null => route('admin.collections.all.after', ['cursor' => $page->next]),
                default => route('admin.collections.after', ['status' => $status, 'cursor' => $page->next]),
            },
        ], $request);
    }

    public function allAfter(Request $request, string $cursor): View
    {
        return $this->index($request, null, $cursor);
    }

    public function show(Request $request, string $id, ?string $n = null): View
    {
        $page = $n === null ? 1 : PublicCollectionController::pageNumber($n);
        $detail = $this->moderation->collection($this->actor($request), $id, $page);
        $collection = $detail->page->collection;
        if ($collection->id !== $id) {
            throw CoreUnavailable::malformed('collection');
        }
        if ($page > $detail->page->pages) {
            abort(404);
        }

        return $this->page('admin.collections.show', [
            'collection' => $collection,
            'items' => $detail->page->items,
            'page' => $page,
            'pages' => $detail->page->pages,
            'reports' => $detail->reports,
            'notes' => $detail->notes,
            'previous' => $page > 1 ? self::pageUrl($id, $page - 1) : null,
            'next' => $page < min(CollectionPage::MAX_PAGES, $detail->page->pages) ? self::pageUrl($id, $page + 1) : null,
            'actions' => $collection->isHidden() ? ['restore', 'remove'] : ['hide', 'remove'],
        ], $request);
    }

    public function moderate(Request $request, string $id, string $action): RedirectResponse
    {
        if (! in_array($action, self::ACTIONS, true)) {
            abort(404);
        }
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.collections.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->collectionAction($this->actor($request), $id, $action, $reason);
        if ($response->status === 200) {
            $after = $response->json['collection'] ?? null;
            $collection = $after === null ? null : Collection::fromArray(Json::asObject($after, 'collection'));
            if (($action === 'remove') !== ($collection === null) || ($collection !== null && $collection->id !== $id)) {
                throw CoreUnavailable::malformed('collection');
            }
            $this->record($request, 'collection.'.$action, 'collection', $id, ['reason' => $reason]);
            if ($action === 'remove') {
                return $this->done($request, 'admin.collections', [], Text::get('admin.collections.removed'));
            }

            return $this->done($request, 'admin.collections.show', ['id' => $id], Text::get('admin.collections.'.($action === 'hide' ? 'hidden' : 'restored')));
        }
        if ($response->status === 409) {
            return $this->fail('admin.collections.show', ['id' => $id], Text::forCode('admin.errors.conflict.', $response->errorCode(), 'admin.errors.conflict.other'));
        }

        throw CoreFailure::from($response);
    }

    private static function pageUrl(string $id, int $page): string
    {
        return $page === 1 ? route('admin.collections.show', ['id' => $id]) : route('admin.collections.page', ['id' => $id, 'n' => $page]);
    }
}
