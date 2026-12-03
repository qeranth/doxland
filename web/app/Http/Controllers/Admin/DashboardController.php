<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Core\Admin\Moderation;
use App\Core\Admin\ScannerHealth;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\View\View;

final class DashboardController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly ScannerHealth $scanner,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function __invoke(Request $request): View
    {
        $row = DB::selectOne(
            <<<'SQL'
                SELECT count(*) AS total,
                       count(*) FILTER (WHERE role <> 'user') AS staff,
                       count(*) FILTER (WHERE banned_at IS NOT NULL) AS banned,
                       count(*) FILTER (WHERE created_at > now() - interval '24 hours') AS recent
                FROM users
                SQL,
        );
        $users = [];
        foreach (['total', 'staff', 'banned', 'recent'] as $field) {
            $value = is_object($row) ? ($row->{$field} ?? 0) : 0;
            $users[$field] = is_int($value) ? $value : 0;
        }

        return $this->page('admin.numbers', [
            'stats' => $this->moderation->stats($this->actor($request)),
            'users' => $users,
            'scanner' => $this->scanner->status(),
        ], $request);
    }
}
