<?php

declare(strict_types=1);

use App\Http\Controllers\Admin\AppealController;
use App\Http\Controllers\Admin\AuditController;
use App\Http\Controllers\Admin\BanController;
use App\Http\Controllers\Admin\BlocklistController;
use App\Http\Controllers\Admin\BulkController;
use App\Http\Controllers\Admin\ChannelController;
use App\Http\Controllers\Admin\CollectionController;
use App\Http\Controllers\Admin\CommentController;
use App\Http\Controllers\Admin\ContestController;
use App\Http\Controllers\Admin\CrewsController;
use App\Http\Controllers\Admin\DashboardController;
use App\Http\Controllers\Admin\FlagController;
use App\Http\Controllers\Admin\GroupsController;
use App\Http\Controllers\Admin\JobController;
use App\Http\Controllers\Admin\NoteController;
use App\Http\Controllers\Admin\PasteController;
use App\Http\Controllers\Admin\PaymentOrdersController;
use App\Http\Controllers\Admin\PaymentReviewController;
use App\Http\Controllers\Admin\PaymentsController;
use App\Http\Controllers\Admin\PhotosController;
use App\Http\Controllers\Admin\PricesController;
use App\Http\Controllers\Admin\QueueController;
use App\Http\Controllers\Admin\RanksController;
use App\Http\Controllers\Admin\ReportController;
use App\Http\Controllers\Admin\StarsController;
use App\Http\Controllers\Admin\TodayController;
use App\Http\Controllers\Admin\TransfersController;
use App\Http\Controllers\Admin\UserController;
use App\Http\Controllers\Public\RevisionController;
use Illuminate\Support\Facades\Route;

Route::middleware(['doxland.session', 'doxland.staff', 'doxland.2fa'])->prefix('admin')->name('admin.')->group(static function (): void {
    Route::get('/', QueueController::class)->name('dashboard');
    Route::get('/numbers', DashboardController::class)->name('numbers');

    Route::get('/contests', [ContestController::class, 'index'])->name('contests');
    Route::get('/contests/{week}', [ContestController::class, 'week'])->name('contests.week');
    Route::post('/contests/{week}/theme', [ContestController::class, 'theme'])->name('contests.theme');
    Route::post('/contests/{week}/entries/{id}/disqualify', [ContestController::class, 'disqualify'])->name('contests.disqualify');
    Route::post('/contests/{week}/entries/{id}/requalify', [ContestController::class, 'requalify'])->name('contests.requalify');
    Route::post('/contests/{week}/votes/release', [ContestController::class, 'release'])->name('contests.votes.release');
    Route::post('/contests/{week}/votes/void', [ContestController::class, 'void'])->name('contests.votes.void');

    Route::get('/reports', [ReportController::class, 'index'])->name('reports');
    Route::get('/reports/status/{status}', [ReportController::class, 'index'])->name('reports.status')->where('status', 'open|resolved|dismissed');
    Route::get('/reports/status/{status}/after/{cursor}', [ReportController::class, 'index'])->name('reports.after')->where('status', 'open|resolved|dismissed');
    Route::get('/reports/target/{target}', [ReportController::class, 'target'])->name('reports.target')->where('target', 'paste|comment|collection|user|photo|message|crew|group');
    Route::get('/reports/target/{target}/after/{cursor}', [ReportController::class, 'target'])->name('reports.target.after')->where('target', 'paste|comment|collection|user|photo|message|crew|group');
    Route::get('/reports/{uuid}', [ReportController::class, 'show'])->name('reports.show');
    Route::post('/reports/{uuid}/resolve', [ReportController::class, 'resolve'])->name('reports.resolve');

    Route::get('/photos', [PhotosController::class, 'index'])->name('photos');
    Route::get('/photos/after/{cursor}', [PhotosController::class, 'index'])->name('photos.after');
    Route::get('/photos/{id}/{position}', [PhotosController::class, 'show'])->name('photos.show');
    Route::get('/photos/{id}/{position}/{variant}', [PhotosController::class, 'image'])->name('photos.variant');
    Route::post('/photos/{id}/{position}/approve', [PhotosController::class, 'approve'])->name('photos.approve');
    Route::post('/photos/{id}/{position}/remove', [PhotosController::class, 'remove'])->name('photos.remove');

    Route::get('/today', [TodayController::class, 'show'])->name('today');
    Route::post('/today/veto', [TodayController::class, 'veto'])->name('today.veto');

    Route::get('/crews', [CrewsController::class, 'index'])->name('crews');
    Route::get('/crews/after/{cursor}', [CrewsController::class, 'index'])->name('crews.after');
    Route::get('/crews/status/{status}', [CrewsController::class, 'status'])->name('crews.status')->where('status', 'held|hidden|reported');
    Route::get('/crews/status/{status}/after/{cursor}', [CrewsController::class, 'status'])->name('crews.status.after')->where('status', 'held|hidden|reported');
    Route::get('/crews/search/{prefix}', [CrewsController::class, 'found'])->name('crews.prefix')->where('prefix', '[a-z][a-z0-9]{0,4}');
    Route::post('/crews/search', [CrewsController::class, 'search'])->name('crews.search');

    Route::get('/groups', [GroupsController::class, 'index'])->name('groups');
    Route::get('/groups/after/{cursor}', [GroupsController::class, 'index'])->name('groups.after');
    Route::get('/groups/{gid}', [GroupsController::class, 'show'])->name('groups.show');
    Route::get('/crews/{tag}', [CrewsController::class, 'show'])->name('crews.show');
    Route::post('/crews/{tag}/{action}', [CrewsController::class, 'act'])->name('crews.act')->where('action', 'reset-name|reset-tag|hide|unhide|remove');

    Route::get('/flags', [FlagController::class, 'index'])->name('flags');
    Route::get('/flags/status/{status}', [FlagController::class, 'index'])->name('flags.status')->where('status', 'open|confirmed|dismissed');
    Route::get('/flags/status/{status}/after/{cursor}', [FlagController::class, 'index'])->name('flags.after')->where('status', 'open|confirmed|dismissed');
    Route::get('/flags/{uuid}', [FlagController::class, 'show'])->name('flags.show');
    Route::post('/flags/{uuid}/resolve', [FlagController::class, 'resolve'])->name('flags.resolve');

    Route::get('/pastes', [PasteController::class, 'index'])->name('pastes');
    Route::get('/pastes/after/{cursor}', [PasteController::class, 'allAfter'])->name('pastes.all.after');
    Route::get('/pastes/status/{status}', [PasteController::class, 'index'])->name('pastes.status')->where('status', 'active|hidden|removed|deleted');
    Route::get('/pastes/status/{status}/after/{cursor}', [PasteController::class, 'index'])->name('pastes.after')->where('status', 'active|hidden|removed|deleted');
    Route::get('/pastes/{id}', [PasteController::class, 'show'])->name('pastes.show');
    Route::post('/pastes/{id}/{action}', [PasteController::class, 'moderate'])->name('pastes.moderate')->where('action', 'hide|remove|restore');
    Route::post('/pastes/{id}/pin', [PasteController::class, 'pin'])->name('pastes.pin');
    Route::post('/pastes/{id}/unpin', [PasteController::class, 'unpin'])->name('pastes.unpin');

    Route::post('/pastes/{id}/notes', [NoteController::class, 'paste'])->name('pastes.notes');
    Route::post('/pastes/{id}/revisions/{n}/remove', [PasteController::class, 'removeRevision'])->name('pastes.revisions.remove')->where('n', RevisionController::REVISION);

    Route::post('/comments/{uuid}/{action}', [CommentController::class, 'moderate'])->name('comments.moderate')->where('action', 'hide|restore|delete');

    Route::get('/appeals', [AppealController::class, 'index'])->name('appeals');
    Route::get('/appeals/status/{status}', [AppealController::class, 'index'])->name('appeals.status')->where('status', 'open|granted|denied|closed');
    Route::get('/appeals/status/{status}/after/{cursor}', [AppealController::class, 'index'])->name('appeals.after')->where('status', 'open|granted|denied|closed');
    Route::get('/appeals/{uuid}', [AppealController::class, 'show'])->name('appeals.show');
    Route::post('/appeals/{uuid}/decide', [AppealController::class, 'decide'])->name('appeals.decide');

    Route::post('/notes/{uuid}/delete', [NoteController::class, 'destroy'])->name('notes.destroy');

    Route::post('/bulk', [BulkController::class, 'preview'])->name('bulk');
    Route::get('/bulk/{token}', [BulkController::class, 'show'])->name('bulk.show')->where('token', '[A-Za-z0-9_-]{43}');
    Route::post('/bulk/{token}/apply', [BulkController::class, 'apply'])->name('bulk.apply')->where('token', '[A-Za-z0-9_-]{43}');

    Route::get('/collections', [CollectionController::class, 'index'])->name('collections');
    Route::get('/collections/after/{cursor}', [CollectionController::class, 'allAfter'])->name('collections.all.after');
    Route::get('/collections/status/{status}', [CollectionController::class, 'index'])->name('collections.status')->where('status', 'active|hidden');
    Route::get('/collections/status/{status}/after/{cursor}', [CollectionController::class, 'index'])->name('collections.after')->where('status', 'active|hidden');
    Route::get('/collections/{id}', [CollectionController::class, 'show'])->name('collections.show');
    Route::get('/collections/{id}/page/{n}', [CollectionController::class, 'show'])->name('collections.page')->where('n', '[2-9]|10');
    Route::post('/collections/{id}/notes', [NoteController::class, 'collection'])->name('collections.notes');
    Route::post('/collections/{id}/{action}', [CollectionController::class, 'moderate'])->name('collections.moderate')->where('action', 'hide|restore');

    Route::get('/users', [UserController::class, 'index'])->name('users');
    Route::get('/users/after/{cursor}', [UserController::class, 'index'])->name('users.after');
    Route::post('/users/search', [UserController::class, 'search'])->name('users.search');
    Route::get('/users/search/{query}', [UserController::class, 'results'])->name('users.results')->where('query', '[a-z0-9_]{1,24}');
    Route::get('/users/{username}', [UserController::class, 'show'])->name('users.show');
    Route::post('/users/{username}/notes', [NoteController::class, 'user'])->name('users.notes');
    Route::post('/users/{username}/channel/restrict', [UserController::class, 'restrictChannel'])->name('users.channel.restrict');
    Route::post('/users/{username}/channel/unrestrict', [UserController::class, 'unrestrictChannel'])->name('users.channel.unrestrict');

    Route::get('/channel', [ChannelController::class, 'index'])->name('channel');
    Route::get('/channel/after/{cursor}', [ChannelController::class, 'allAfter'])->name('channel.after');
    Route::get('/channel/state/{state}', [ChannelController::class, 'index'])->name('channel.state')->where('state', ChannelController::STATE);
    Route::get('/channel/state/{state}/after/{cursor}', [ChannelController::class, 'index'])->name('channel.state.after')->where('state', ChannelController::STATE);
    Route::post('/channel/pastes/{id}/suppress', [ChannelController::class, 'suppress'])->name('channel.suppress');
    Route::post('/channel/pastes/{id}/unsuppress', [ChannelController::class, 'unsuppress'])->name('channel.unsuppress');

    Route::middleware(['doxland.reauth'])->group(static function (): void {
        Route::post('/collections/{id}/remove', [CollectionController::class, 'moderate'])->name('collections.remove')->defaults('action', 'remove');
    });

    Route::middleware(['doxland.admin'])->group(static function (): void {
        Route::get('/blocklist', [BlocklistController::class, 'index'])->name('blocklist');
        Route::get('/blocklist/after/{cursor}', [BlocklistController::class, 'index'])->name('blocklist.after');
        Route::get('/bans', [BanController::class, 'index'])->name('bans');
        Route::get('/bans/after/{cursor}', [BanController::class, 'index'])->name('bans.after');
        Route::get('/audit', [AuditController::class, 'index'])->name('audit');
        Route::get('/audit/before/{seq}', [AuditController::class, 'index'])->name('audit.before')->where('seq', '[1-9][0-9]{0,17}');
        Route::get('/audit/core', [AuditController::class, 'core'])->name('audit.core');
        Route::get('/audit/core/before/{seq}', [AuditController::class, 'core'])->name('audit.core.before')->where('seq', '[1-9][0-9]{0,17}');
        Route::post('/audit/verify', [AuditController::class, 'verify'])->name('audit.verify');
        Route::get('/jobs', [JobController::class, 'index'])->name('jobs');
        Route::get('/jobs/status/{state}', [JobController::class, 'index'])->name('jobs.status')->where('state', 'dead|queued|running');
        Route::get('/jobs/status/{state}/after/{cursor}', [JobController::class, 'index'])->name('jobs.after')->where('state', 'dead|queued|running');
        Route::get('/audit/pay', [AuditController::class, 'pay'])->name('audit.pay');
        Route::get('/audit/pay/before/{seq}', [AuditController::class, 'pay'])->name('audit.pay.before')->where('seq', '[1-9][0-9]{0,17}');
        Route::get('/audit/tg', [AuditController::class, 'tg'])->name('audit.tg');
        Route::get('/audit/tg/before/{seq}', [AuditController::class, 'tg'])->name('audit.tg.before')->where('seq', '[1-9][0-9]{0,17}');

        Route::prefix('payments')->name('payments.')->group(static function (): void {
            Route::get('/', [PaymentsController::class, 'overview'])->name('overview');
            Route::get('/health', [PaymentsController::class, 'health'])->name('health');
            Route::get('/networks', [PaymentsController::class, 'networks'])->name('networks');
            Route::get('/ledger', [PaymentsController::class, 'ledger'])->name('ledger');
            Route::get('/ledger/after/{cursor}', [PaymentsController::class, 'ledger'])->name('ledger.after');
            Route::get('/orders', [PaymentOrdersController::class, 'index'])->name('orders');
            Route::get('/orders/after/{cursor}', [PaymentOrdersController::class, 'allAfter'])->name('orders.after');
            Route::get('/orders/status/{state}', [PaymentOrdersController::class, 'index'])->name('orders.status')->where('state', PaymentOrdersController::STATE);
            Route::get('/orders/status/{state}/after/{cursor}', [PaymentOrdersController::class, 'index'])->name('orders.status.after')->where('state', PaymentOrdersController::STATE);
            Route::get('/orders/{ref}', [PaymentOrdersController::class, 'show'])->name('orders.show')->where('ref', PaymentOrdersController::REF);
            Route::get('/transfers', [TransfersController::class, 'index'])->name('transfers');
            Route::get('/transfers/after/{cursor}', [TransfersController::class, 'allAfter'])->name('transfers.after');
            Route::get('/transfers/status/{state}', [TransfersController::class, 'index'])->name('transfers.status')->where('state', TransfersController::STATE);
            Route::get('/transfers/status/{state}/after/{cursor}', [TransfersController::class, 'index'])->name('transfers.status.after')->where('state', TransfersController::STATE);
            Route::get('/transfers/{uuid}', [TransfersController::class, 'show'])->name('transfers.show');
            Route::get('/review', [PaymentReviewController::class, 'index'])->name('review');
            Route::get('/review/after/{cursor}', [PaymentReviewController::class, 'allAfter'])->name('review.after');
            Route::get('/review/status/{state}', [PaymentReviewController::class, 'index'])->name('review.status')->where('state', PaymentReviewController::STATE);
            Route::get('/review/status/{state}/after/{cursor}', [PaymentReviewController::class, 'index'])->name('review.status.after')->where('state', PaymentReviewController::STATE);
            Route::get('/review/{uuid}', [PaymentReviewController::class, 'show'])->name('review.show');
            Route::get('/stars', [StarsController::class, 'index'])->name('stars');
            Route::get('/stars/after/{cursor}', [StarsController::class, 'index'])->name('stars.after');
            Route::get('/stars/{uuid}', [StarsController::class, 'show'])->name('stars.show');
            Route::get('/prices', [PricesController::class, 'index'])->name('prices');
            Route::post('/prices/preview', [PricesController::class, 'preview'])->name('prices.preview');
            Route::get('/prices/preview/{token}', [PricesController::class, 'showPreview'])->name('prices.preview.show');
        });

        Route::get('/ranks', [RanksController::class, 'index'])->name('ranks');
        Route::get('/ranks/after/{cursor}', [RanksController::class, 'allAfter'])->name('ranks.after');
        Route::get('/ranks/{rank}', [RanksController::class, 'index'])->name('ranks.rank')->where('rank', 'rich|elite');
        Route::get('/ranks/{rank}/after/{cursor}', [RanksController::class, 'index'])->name('ranks.rank.after')->where('rank', 'rich|elite');

        Route::middleware(['doxland.reauth'])->group(static function (): void {
            Route::post('/pastes/{id}/purge', [PasteController::class, 'purge'])->name('pastes.purge');
            Route::post('/pastes/{id}/block', [PasteController::class, 'block'])->name('pastes.block');
            Route::post('/pastes/{id}/ban-creator', [PasteController::class, 'banCreator'])->name('pastes.ban_creator');
            Route::post('/users/{username}/ban', [UserController::class, 'ban'])->name('users.ban');
            Route::post('/users/{username}/unban', [UserController::class, 'unban'])->name('users.unban');
            Route::post('/users/{username}/role', [UserController::class, 'role'])->name('users.role');
            Route::post('/blocklist', [BlocklistController::class, 'store'])->name('blocklist.store');
            Route::post('/blocklist/{uuid}/delete', [BlocklistController::class, 'destroy'])->name('blocklist.destroy');
            Route::post('/bans/{uuid}/lift', [BanController::class, 'lift'])->name('bans.lift');
            Route::post('/jobs/{id}/retry', [JobController::class, 'retry'])->name('jobs.retry')->where('id', '[1-9][0-9]{0,17}');
            Route::post('/payments/orders/{ref}/refund', [PaymentOrdersController::class, 'refund'])->name('payments.orders.refund')->where('ref', PaymentOrdersController::REF);
            Route::post('/payments/review/{uuid}/resolve', [PaymentReviewController::class, 'resolve'])->name('payments.review.resolve');
            Route::post('/payments/stars/{uuid}/refund', [StarsController::class, 'refund'])->name('payments.stars.refund');
            Route::post('/payments/ledger/verify', [PaymentsController::class, 'verify'])->name('payments.ledger.verify');
            Route::post('/payments/prices/preview/{token}/apply', [PricesController::class, 'apply'])->name('payments.prices.apply');
            Route::post('/payments/watchers/{network}/rescan', [PaymentsController::class, 'rescan'])->name('payments.rescan')->where('network', PaymentsController::NETWORK);
            Route::post('/users/{username}/rank', [UserController::class, 'rank'])->name('users.rank');
            Route::post('/users/{username}/telegram/unlink', [UserController::class, 'unlinkTelegram'])->name('users.telegram.unlink');
            Route::post('/users/{username}/badges/{code}/revoke', [UserController::class, 'revokeBadge'])->name('users.badges.revoke')->where('code', '[a-z_]{3,24}');
            Route::post('/groups/{gid}/close', [GroupsController::class, 'close'])->name('groups.close');
            Route::post('/users/{username}/groups/{action}', [GroupsController::class, 'suspension'])->name('users.groups')->where('action', 'suspend|lift');
        });
    });
});
