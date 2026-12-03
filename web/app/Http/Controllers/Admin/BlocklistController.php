<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Data\BlockedHash;
use App\Core\CoreFailure;
use App\Core\Data\Json;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class BlocklistController extends AdminController
{
    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->moderation->blocklist($this->actor($request), $cursor);

        return $this->page('admin.blocklist', [
            'entries' => $page->items,
            'next' => $page->next === null ? null : route('admin.blocklist.after', ['cursor' => $page->next]),
            'kinds' => BlockedHash::KINDS,
        ], $request);
    }

    public function store(Request $request): RedirectResponse
    {
        $kind = FormInput::choice($request, 'kind', BlockedHash::KINDS);
        $hash = mb_strtolower(trim(FormInput::string($request, 'hash', 128) ?? ''));
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($kind === null || preg_match('/\A[0-9a-f]{64}\z/', $hash) !== 1 || $reason === null) {
            return $this->fail('admin.blocklist', [], Text::get('admin.blocklist.invalid'));
        }
        $response = $this->moderation->addBlockedHash($this->actor($request), $kind, $hash, $reason);
        if ($response->status === 201) {
            $entry = BlockedHash::fromArray(Json::object($response->json, 'entry'));
            $this->record($request, 'blocklist.add', 'blocklist', $entry->id, ['kind' => $kind, 'hash' => $hash, 'reason' => $reason]);

            return $this->done($request, 'admin.blocklist', [], Text::get('admin.blocklist.added'));
        }
        if ($response->status === 409) {
            return $this->fail('admin.blocklist', [], Text::get('admin.blocklist.duplicate'));
        }

        throw CoreFailure::from($response);
    }

    public function destroy(Request $request, string $uuid): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.blocklist', [], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->removeBlockedHash($this->actor($request), $uuid, $reason);
        if ($response->status === 204) {
            $this->record($request, 'blocklist.remove', 'blocklist', $uuid, ['reason' => $reason]);

            return $this->done($request, 'admin.blocklist', [], Text::get('admin.blocklist.removed'));
        }
        if ($response->status === 404) {
            return $this->fail('admin.blocklist', [], Text::get('admin.blocklist.not_found'));
        }

        throw CoreFailure::from($response);
    }
}
