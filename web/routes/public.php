<?php

declare(strict_types=1);

use App\Http\Controllers\Account\DmProxyController;
use App\Http\Controllers\Account\FriendsController;
use App\Http\Controllers\Account\GroupsController;
use App\Http\Controllers\Account\MessagesController;
use App\Http\Controllers\Account\UploadController;
use App\Http\Controllers\Public\AppealController;
use App\Http\Controllers\Public\ArchiveController;
use App\Http\Controllers\Public\BookmarkController;
use App\Http\Controllers\Public\BrowseController;
use App\Http\Controllers\Public\CollectController;
use App\Http\Controllers\Public\CollectionController;
use App\Http\Controllers\Public\CommentController;
use App\Http\Controllers\Public\ContestController;
use App\Http\Controllers\Public\CrewController;
use App\Http\Controllers\Public\DiscoverController;
use App\Http\Controllers\Public\EmbedController;
use App\Http\Controllers\Public\FeedController;
use App\Http\Controllers\Public\HomeController;
use App\Http\Controllers\Public\LanguageController;
use App\Http\Controllers\Public\LiveController;
use App\Http\Controllers\Public\OnionController;
use App\Http\Controllers\Public\PageController;
use App\Http\Controllers\Public\PasteActionController;
use App\Http\Controllers\Public\PasteCreateController;
use App\Http\Controllers\Public\PasteDeleteController;
use App\Http\Controllers\Public\PasteEditController;
use App\Http\Controllers\Public\PasteViewController;
use App\Http\Controllers\Public\PeopleController;
use App\Http\Controllers\Public\PhotoController;
use App\Http\Controllers\Public\PrefsController;
use App\Http\Controllers\Public\RanksController;
use App\Http\Controllers\Public\ReactionController;
use App\Http\Controllers\Public\ReportController;
use App\Http\Controllers\Public\RevisionController;
use App\Http\Controllers\Public\SearchController;
use App\Http\Controllers\Public\ShareController;
use App\Http\Controllers\Public\StatsController;
use App\Http\Controllers\Public\TodayController;
use App\Http\Controllers\Public\ToolsController;
use App\Http\Controllers\Public\TrendingController;
use App\Http\Controllers\Public\UserController;
use App\Http\Controllers\Public\UserReportController;
use App\Http\Controllers\Public\VaultEntryController;
use App\Http\Controllers\Public\VerifyController;
use App\Http\Middleware\CookielessPageCache;
use Illuminate\Support\Facades\Route;

Route::get('/', HomeController::class)->name('home');

Route::get('/new', [PasteCreateController::class, 'create'])->name('paste.new');
Route::post('/new', [PasteCreateController::class, 'store'])->name('paste.store');

Route::get('/p/{id}', [PasteViewController::class, 'show'])->name('paste.show');
Route::get('/p/{id}/as/{view}', [PasteViewController::class, 'showAs'])->name('paste.as');
Route::post('/p/{id}/read', [PasteViewController::class, 'burn'])->name('paste.burn');
Route::get('/p/{id}/comments/after/{cursor}', [PasteViewController::class, 'comments'])->name('paste.comments');

Route::get('/p/{id}/download', [PasteActionController::class, 'download'])->name('paste.download');
Route::post('/p/{id}/fork', [PasteActionController::class, 'fork'])->name('paste.fork');
Route::get('/p/{id}/token', [PasteActionController::class, 'token'])->name('paste.token');

Route::get('/p/{id}/history', [RevisionController::class, 'history'])->name('paste.history');
Route::get('/p/{id}/rev/{n}', [RevisionController::class, 'show'])->name('paste.revision')->where('n', RevisionController::REVISION);
Route::get('/p/{id}/rev/{n}/as/{view}', [RevisionController::class, 'showAs'])->name('paste.revision.as')->where('n', RevisionController::REVISION);
Route::get('/p/{id}/diff/{a}/{b}', [RevisionController::class, 'diff'])->name('paste.diff')
    ->where(['a' => RevisionController::REVISION, 'b' => RevisionController::REVISION]);
Route::get('/p/{id}/forks', [RevisionController::class, 'forks'])->name('paste.forks');
Route::get('/p/{id}/forks/after/{cursor}', [RevisionController::class, 'forks'])->name('paste.forks.after');
Route::get('/p/{id}/qr', [ShareController::class, 'show'])->name('paste.qr');
Route::get('/p/{id}/qr.svg', [ShareController::class, 'svg'])->name('paste.qr.svg');

Route::get('/p/{id}/embed', EmbedController::class)
    ->withoutMiddleware('web')
    ->middleware(['doxland.class:embed', CookielessPageCache::class])
    ->name('paste.embed');

Route::middleware(['auth', 'doxland.session'])->group(static function (): void {
    Route::post('/p/{id}/rev/{n}/remove', [RevisionController::class, 'remove'])->name('paste.revision.remove')->where('n', RevisionController::REVISION);
    Route::get('/p/{id}/edit', [PasteEditController::class, 'edit'])->name('paste.edit');
    Route::post('/p/{id}/edit', [PasteEditController::class, 'update'])->name('paste.update');
    Route::post('/p/{id}/bookmark', [BookmarkController::class, 'store'])->name('paste.bookmark');
    Route::post('/p/{id}/unbookmark', [BookmarkController::class, 'destroy'])->name('paste.unbookmark');
    Route::get('/p/{id}/collect', [CollectController::class, 'show'])->name('paste.collect');
    Route::post('/p/{id}/collect', [CollectController::class, 'store'])->name('paste.collect.store');
    Route::get('/p/{id}/appeal', [AppealController::class, 'show'])->name('paste.appeal');
    Route::post('/p/{id}/appeal', [AppealController::class, 'store'])->name('paste.appeal.store');
});

Route::get('/p/{id}/delete', [PasteDeleteController::class, 'confirm'])->name('paste.delete');
Route::post('/p/{id}/delete', [PasteDeleteController::class, 'destroy'])->name('paste.destroy');

Route::get('/p/{id}/report', [ReportController::class, 'paste'])->name('paste.report');
Route::get('/p/{id}/report/c/{uuid}', [ReportController::class, 'comment'])->name('comment.report');
Route::post('/p/{id}/report', [ReportController::class, 'store'])->name('paste.report.store');
Route::get('/p/{id}/report/photo/{att}', [ReportController::class, 'photo'])->name('photo.report');
Route::post('/p/{id}/report/photo/{att}', [ReportController::class, 'storePhoto'])->name('photo.report.store');

Route::get('/live', [LiveController::class, 'index'])->name('live');
Route::get('/live/after/{cursor}', [LiveController::class, 'index'])->name('live.after');
Route::get('/j/live/after/{seq}', [LiveController::class, 'after'])->name('j.live')->where('seq', '0|[1-9][0-9]{0,17}');
Route::get('/today', [TodayController::class, 'show'])->name('today');
Route::get('/today/{date}', [TodayController::class, 'show'])->name('today.day')->where('date', '20[0-9]{2}-[01][0-9]-[0-3][0-9]');
Route::get('/days', [TodayController::class, 'days'])->name('days');
Route::get('/days/after/{cursor}', [TodayController::class, 'days'])->name('days.after');

Route::get('/crew/{tag}', [CrewController::class, 'show'])->name('crew.show');
Route::get('/crew/{tag}/after/{cursor}', [CrewController::class, 'show'])->name('crew.show.after');
Route::get('/crew/{tag}/members', [CrewController::class, 'members'])->name('crew.members');
Route::get('/crew/{tag}/members/after/{cursor}', [CrewController::class, 'members'])->name('crew.members.after');
Route::get('/crew/{tag}/report', [CrewController::class, 'report'])->name('crew.report');
Route::post('/crew/{tag}/report', [CrewController::class, 'storeReport'])->name('crew.report.store');

Route::middleware(['auth', 'doxland.session'])->group(static function (): void {
    Route::post('/uploads', [UploadController::class, 'start'])->name('uploads.start');
    Route::post('/uploads/{uuid}/discard', [UploadController::class, 'discard'])->name('uploads.discard');
    Route::get('/p/{id}/photos/{position}/{variant}', [PhotoController::class, 'held'])->name('paste.photo.held');
    Route::put('/p/{id}/vault-entry', VaultEntryController::class)->name('paste.vault');

    Route::middleware(['doxland.messages'])->group(static function (): void {
        Route::get('/messages', [MessagesController::class, 'index'])->name('messages');
        Route::get('/messages/after/{cursor}', [MessagesController::class, 'index'])->name('messages.after');
        Route::get('/messages/requests', [MessagesController::class, 'requests'])->name('messages.requests');
        Route::get('/messages/requests/after/{cursor}', [MessagesController::class, 'requests'])->name('messages.requests.after');
        Route::get('/messages/new', [MessagesController::class, 'create'])->name('messages.new');
        Route::post('/messages/new', [MessagesController::class, 'start'])->name('messages.start');
        Route::get('/messages/{username}', [MessagesController::class, 'show'])->name('messages.show');
        Route::get('/messages/{username}/report', [MessagesController::class, 'report'])->name('messages.report');
        Route::post('/messages/{username}/report', [MessagesController::class, 'storeReport'])->name('messages.report.store');
        Route::post('/messages/{username}/{action}', [MessagesController::class, 'act'])->name('messages.act')->where('action', 'accept|decline|mute|unmute|delete');
        Route::post('/j/dm/live-token', [DmProxyController::class, 'liveToken'])->name('j.dm.live');
        Route::match(['GET', 'POST', 'PUT', 'DELETE'], '/j/dm/{path}', DmProxyController::class)->where('path', DmProxyController::PATH)->name('j.dm');

        Route::get('/groups', [GroupsController::class, 'index'])->name('groups');
        Route::get('/groups/after/{cursor}', [GroupsController::class, 'index'])->name('groups.after');
        Route::get('/groups/invites', [GroupsController::class, 'invites'])->name('groups.invites');
        Route::get('/groups/new', [GroupsController::class, 'create'])->name('groups.new');
        Route::get('/groups/{gid}', [GroupsController::class, 'show'])->name('groups.show');
        Route::get('/groups/{gid}/members', [GroupsController::class, 'members'])->name('groups.members');
        Route::get('/groups/{gid}/members/after/{cursor}', [GroupsController::class, 'members'])->name('groups.members.after');
        Route::get('/groups/{gid}/settings', [GroupsController::class, 'settings'])->name('groups.settings');
        Route::get('/groups/{gid}/report', [GroupsController::class, 'report'])->name('groups.report');
        Route::post('/groups/{gid}/report', [GroupsController::class, 'storeReport'])->name('groups.report.store');
        Route::post('/groups/{gid}/{action}', [GroupsController::class, 'act'])->name('groups.act')->where('action', 'mute|unmute');
        Route::get('/crew/{tag}/chat', [CrewController::class, 'chat'])->name('crew.chat');
    });

    Route::get('/friends', [FriendsController::class, 'index'])->name('friends');
    Route::get('/friends/after/{cursor}', [FriendsController::class, 'index'])->name('friends.after');
    Route::get('/friends/requests', [FriendsController::class, 'requests'])->name('friends.requests');
    Route::get('/friends/requests/after/{cursor}', [FriendsController::class, 'requests'])->name('friends.requests.after');
    Route::get('/friends/sent', [FriendsController::class, 'sent'])->name('friends.sent');
    Route::get('/friends/sent/after/{cursor}', [FriendsController::class, 'sent'])->name('friends.sent.after');
    Route::post('/friends/{username}/{action}', [FriendsController::class, 'act'])->name('friends.act')->where('action', 'request|cancel|accept|decline|remove');

    Route::get('/crews/new', [CrewController::class, 'create'])->name('crews.new');
    Route::post('/crews/new', [CrewController::class, 'store'])->name('crews.store');
    Route::get('/crew/{tag}/settings', [CrewController::class, 'settings'])->name('crew.settings');
    Route::post('/crew/{tag}/settings', [CrewController::class, 'update'])->name('crew.settings.update');
    Route::post('/crew/{tag}/join', [CrewController::class, 'join'])->name('crew.join');
    Route::post('/crew/{tag}/decline', [CrewController::class, 'decline'])->name('crew.decline');
    Route::post('/crew/{tag}/ask', [CrewController::class, 'ask'])->name('crew.ask');
    Route::post('/crew/{tag}/leave', [CrewController::class, 'leave'])->name('crew.leave');
    Route::post('/crew/{tag}/invite', [CrewController::class, 'invite'])->name('crew.invite');
    Route::post('/crew/{tag}/invites/{username}/cancel', [CrewController::class, 'cancel'])->name('crew.invites.cancel');
    Route::post('/crew/{tag}/requests/{username}/accept', [CrewController::class, 'accept'])->name('crew.requests.accept');
    Route::post('/crew/{tag}/requests/{username}/decline', [CrewController::class, 'refuse'])->name('crew.requests.decline');
    Route::post('/crew/{tag}/members/{username}/role', [CrewController::class, 'role'])->name('crew.members.role');
    Route::post('/crew/{tag}/members/{username}/remove', [CrewController::class, 'remove'])->name('crew.members.remove');
    Route::middleware(['doxland.reauth'])->group(static function (): void {
        Route::post('/crew/{tag}/transfer', [CrewController::class, 'transfer'])->name('crew.transfer');
        Route::post('/crew/{tag}/delete', [CrewController::class, 'destroy'])->name('crew.delete');
    });
});

Route::middleware(['auth', 'doxland.session'])->group(static function (): void {
    Route::post('/p/{id}/comments', [CommentController::class, 'store'])->name('comment.store');
    Route::post('/comments/{uuid}/delete', [CommentController::class, 'destroy'])->name('comment.destroy');
});

Route::get('/archive', [ArchiveController::class, 'index'])->name('archive');
Route::get('/archive/after/{cursor}', [ArchiveController::class, 'index'])->name('archive.after');
Route::get('/archive/kind/{kind}', [ArchiveController::class, 'kind'])->name('archive.kind');
Route::get('/archive/kind/{kind}/after/{cursor}', [ArchiveController::class, 'kind'])->name('archive.kind.after');

Route::get('/search', [SearchController::class, 'form'])->name('search');
Route::post('/search', [SearchController::class, 'submit'])->name('search.submit');
Route::get('/search/{query}', [SearchController::class, 'results'])->name('search.results');
Route::get('/search/{query}/after/{cursor}', [SearchController::class, 'results'])->name('search.results.after');
Route::get('/search/{query}/kind/{kind}', [SearchController::class, 'kind'])->name('search.kind');
Route::get('/search/{query}/kind/{kind}/after/{cursor}', [SearchController::class, 'kind'])->name('search.kind.after');

Route::get('/u/{username}', [UserController::class, 'show'])->name('user.show');
Route::get('/u/{username}/after/{cursor}', [UserController::class, 'show'])->name('user.show.after');
Route::get('/u/{username}/collections', [CollectionController::class, 'ofUser'])->name('user.collections');
Route::get('/u/{username}/friends', [FriendsController::class, 'ofUser'])->name('user.friends');
Route::get('/u/{username}/friends/after/{cursor}', [FriendsController::class, 'ofUser'])->name('user.friends.after');
Route::get('/u/{username}/collections/after/{cursor}', [CollectionController::class, 'ofUser'])->name('user.collections.after');

Route::get('/c/{id}', [CollectionController::class, 'show'])->name('collection.show');
Route::get('/c/{id}/page/{n}', [CollectionController::class, 'show'])->name('collection.page')->where('n', '[2-9]|10');
Route::get('/c/{id}/report', [CollectionController::class, 'report'])->name('collection.report');
Route::post('/c/{id}/report', [CollectionController::class, 'storeReport'])->name('collection.report.store');

Route::get('/trending', TrendingController::class)->name('trending');
Route::get('/browse', [BrowseController::class, 'index'])->name('browse');
Route::get('/browse/after/{cursor}', [BrowseController::class, 'index'])->name('browse.after');
Route::get('/best', [BrowseController::class, 'best'])->name('best');
Route::get('/best/{week}', [BrowseController::class, 'best'])->name('best.week');
Route::get('/p/{id}/next', [DiscoverController::class, 'next'])->name('paste.next');
Route::get('/random', [DiscoverController::class, 'random'])->name('random');
Route::get('/j/recent', [DiscoverController::class, 'recent'])->name('j.recent');
Route::get('/j/peek/{id}', [DiscoverController::class, 'peek'])->name('j.peek');
Route::get('/u/{username}/report', [UserReportController::class, 'show'])->name('user.report');
Route::post('/u/{username}/report', [UserReportController::class, 'store'])->name('user.report.store');
Route::get('/contest', [ContestController::class, 'current'])->name('contest');
Route::get('/contest/{week}', [ContestController::class, 'week'])->name('contest.week');
Route::get('/contests', [ContestController::class, 'index'])->name('contests');
Route::get('/contests/after/{cursor}', [ContestController::class, 'index'])->name('contests.after');
Route::get('/tools/banner', [ToolsController::class, 'banner'])->name('tools.banner');
Route::get('/keyboard', [ToolsController::class, 'keyboard'])->name('keyboard');

Route::middleware(['auth', 'doxland.session'])->group(static function (): void {
    Route::get('/following', [BrowseController::class, 'following'])->name('following');
    Route::get('/following/after/{cursor}', [BrowseController::class, 'following'])->name('following.after');
    Route::post('/p/{id}/react', [ReactionController::class, 'paste'])->name('paste.react');
    Route::post('/comments/{uuid}/react', [ReactionController::class, 'comment'])->name('comment.react');
    Route::post('/u/{username}/follow', [PeopleController::class, 'follow'])->name('user.follow');
    Route::post('/u/{username}/unfollow', [PeopleController::class, 'unfollow'])->name('user.unfollow');
    Route::post('/u/{username}/block', [PeopleController::class, 'block'])->name('user.block');
    Route::post('/u/{username}/unblock', [PeopleController::class, 'unblock'])->name('user.unblock');
    Route::get('/u/{username}/followers', [PeopleController::class, 'followers'])->name('user.followers');
    Route::get('/u/{username}/followers/after/{cursor}', [PeopleController::class, 'followers'])->name('user.followers.after');
    Route::get('/u/{username}/following', [PeopleController::class, 'following'])->name('user.following');
    Route::get('/u/{username}/following/after/{cursor}', [PeopleController::class, 'following'])->name('user.following.after');
    Route::get('/contest/{week}/enter', [ContestController::class, 'enter'])->name('contest.enter');
    Route::post('/contest/{week}/enter', [ContestController::class, 'store'])->name('contest.enter.store');
    Route::post('/contest/{week}/withdraw', [ContestController::class, 'withdraw'])->name('contest.withdraw');
    Route::post('/contest/{week}/vote', [ContestController::class, 'vote'])->name('contest.vote');
});
Route::get('/stats', StatsController::class)->name('stats');
Route::get('/verify', VerifyController::class)->name('verify');
Route::get('/onion', OnionController::class)->name('onion');

Route::withoutMiddleware('web')->middleware('doxland.class:feed')->group(static function (): void {
    Route::get('/feed/recent.atom', [FeedController::class, 'recent'])->name('feed.recent');
    Route::get('/u/{username}/feed.atom', [FeedController::class, 'user'])->name('feed.user');
    Route::get('/c/{id}/feed.atom', [FeedController::class, 'collection'])->name('feed.collection');
});

Route::get('/docs/api', [PageController::class, 'api'])->name('docs.api');
Route::get('/docs/cli', [PageController::class, 'cli'])->name('docs.cli');
Route::get('/tos', [PageController::class, 'tos'])->name('tos');
Route::get('/privacy', [PageController::class, 'privacy'])->name('privacy');
Route::get('/rules', [PageController::class, 'rules'])->name('rules');
Route::get('/contact', [PageController::class, 'contact'])->name('contact');

Route::get('/ranks', [RanksController::class, 'index'])->name('ranks');
Route::get('/ranks/orders/{dashed}', [RanksController::class, 'dashed'])->name('ranks.order.dashed')->where('dashed', RanksController::DASHED_REF);
Route::middleware(['auth', 'doxland.session'])->prefix('ranks')->name('ranks.')->group(static function (): void {
    Route::get('/buy/{product}', [RanksController::class, 'buy'])->name('buy')->where('product', RanksController::PRODUCT);
    Route::post('/buy/{product}', [RanksController::class, 'store'])->name('buy.store')->where('product', RanksController::PRODUCT);
    Route::get('/orders/{ref}', [RanksController::class, 'order'])->name('order')->where('ref', RanksController::REF);
    Route::get('/orders/{ref}/status', [RanksController::class, 'status'])->name('order.status')->where('ref', RanksController::REF);
    Route::post('/orders/{ref}/cancel', [RanksController::class, 'cancel'])->name('order.cancel')->where('ref', RanksController::REF);
    Route::post('/orders/{ref}/remainder', [RanksController::class, 'remainder'])->name('order.remainder')->where('ref', RanksController::REF);
    Route::post('/orders/{ref}/claim', [RanksController::class, 'claim'])->name('order.claim')->where('ref', RanksController::REF);
    Route::post('/orders/{ref}/stars-link', [RanksController::class, 'starsLink'])->name('order.stars_link')->where('ref', RanksController::REF);
});

Route::get('/language', [LanguageController::class, 'show'])->name('language.show');
Route::post('/language', [LanguageController::class, 'update'])->name('language');
Route::post('/prefs/code', [PrefsController::class, 'code'])->name('prefs.code');
Route::post('/prefs/theme', [PrefsController::class, 'theme'])->name('prefs.theme');
Route::post('/prefs/keys', [PrefsController::class, 'keys'])->name('prefs.keys');

Route::fallback(static function (): never {
    abort(404);
});

Route::match(['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'], '{fallbackPlaceholder}', static function (): never {
    abort(404);
})->where('fallbackPlaceholder', '.*')->fallback();
