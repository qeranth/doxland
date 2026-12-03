<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Auth\AdminAudit;
use Illuminate\Console\Command;

final class AuditVerify extends Command
{
    protected $signature = 'doxland:audit-verify';

    protected $description = 'Verify the hash chain of the web admin audit log';

    public function handle(AdminAudit $audit): int
    {
        $result = $audit->verify();
        if ($result->ok) {
            $this->info('admin audit chain ok: '.$result->checked.' entries checked');

            return self::SUCCESS;
        }
        $this->error('admin audit chain broken at seq '.$result->firstBadSeq.' ('.$result->checked.' entries checked)');

        return self::FAILURE;
    }
}
