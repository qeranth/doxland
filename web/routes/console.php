<?php

declare(strict_types=1);

use Illuminate\Support\Facades\Schedule;

Schedule::command('doxland:prune-auth')->hourly();
Schedule::command('doxland:seal-migrate')->everyMinute()->withoutOverlapping(10);
Schedule::command('doxland:directory-sync')->everyMinute()->withoutOverlapping(10);
Schedule::command('doxland:keys-rewrap')->everyTenMinutes()->withoutOverlapping(10);
