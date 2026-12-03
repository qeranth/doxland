<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\Bans;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Data\Ban;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\Data\Json;
use App\Models\User;
use App\Social\Directory;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\View\View;

final class BanController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly Bans $bans,
        private readonly Directory $directory,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->moderation->bans($this->actor($request), $cursor);
        $userIds = [];
        foreach ($page->items as $ban) {
            if ($ban->kind === 'user') {
                $userIds[] = $ban->subject;
            }
        }
        $names = $userIds === []
            ? []
            : User::query()->whereIn('id', $userIds)->pluck('username', 'id')->all();

        return $this->page('admin.bans', [
            'bans' => $page->items,
            'names' => $names,
            'next' => $page->next === null ? null : route('admin.bans.after', ['cursor' => $page->next]),
        ], $request);
    }

    public function lift(Request $request, string $uuid): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.bans', [], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->liftBan($this->actor($request), $uuid, $reason);
        if ($response->status === 404 || $response->status === 409) {
            return $this->fail('admin.bans', [], Text::get('admin.bans.not_found'));
        }
        if ($response->status !== 200) {
            throw CoreFailure::from($response);
        }
        $ban = Ban::fromArray(Json::object($response->json, 'ban'));
        DB::transaction(function () use ($request, $ban, $reason): void {
            if ($ban->kind === 'user') {
                $this->bans->unban($ban->subject);
            }
            $this->record($request, 'ban.lift', 'ban', $ban->id, ['kind' => $ban->kind, 'subject' => $ban->subject, 'reason' => $reason]);
        });
        if ($ban->kind === 'user') {
            $this->directory->pushQuietly($ban->subject);
        }

        return $this->done($request, 'admin.bans', [], Text::get('admin.bans.lifted'));
    }
}
