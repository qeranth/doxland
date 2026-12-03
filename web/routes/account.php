<?php

declare(strict_types=1);

use App\Http\Controllers\Account\ApiKeyController;
use App\Http\Controllers\Account\BadgesController;
use App\Http\Controllers\Account\BlockedController;
use App\Http\Controllers\Account\CollectionController;
use App\Http\Controllers\Account\CrewController;
use App\Http\Controllers\Account\DeleteAccountController;
use App\Http\Controllers\Account\FriendsController;
use App\Http\Controllers\Account\InboxController;
use App\Http\Controllers\Account\KeyringController;
use App\Http\Controllers\Account\LibraryController;
use App\Http\Controllers\Account\LoginController;
use App\Http\Controllers\Account\MessageSettingsController;
use App\Http\Controllers\Account\NotificationsController;
use App\Http\Controllers\Account\OwnPastesController;
use App\Http\Controllers\Account\PasskeyController;
use App\Http\Controllers\Account\PasswordController;
use App\Http\Controllers\Account\ProfileController;
use App\Http\Controllers\Account\RankController;
use App\Http\Controllers\Account\ReauthController;
use App\Http\Controllers\Account\RegisterController;
use App\Http\Controllers\Account\SecurityController;
use App\Http\Controllers\Account\SessionController;
use App\Http\Controllers\Account\ShowcaseController;
use App\Http\Controllers\Account\SignInBackController;
use App\Http\Controllers\Account\TelegramController;
use App\Http\Controllers\Account\TwoFactorController;
use App\Http\Controllers\Account\TwoFactorLoginController;
use Illuminate\Support\Facades\Route;

Route::middleware(['guest'])->group(static function (): void {
    Route::get('/login', [LoginController::class, 'show'])->name('login');
    Route::post('/login', [LoginController::class, 'store'])->name('login.store');
    Route::get('/login/2fa', [TwoFactorLoginController::class, 'show'])->name('login.2fa');
    Route::post('/login/2fa', [TwoFactorLoginController::class, 'store'])->name('login.2fa.store');
    Route::get('/register', [RegisterController::class, 'show'])->name('register');
    Route::post('/register', [RegisterController::class, 'store'])->name('register.store');
    Route::middleware(['doxland.passkeys'])->group(static function (): void {
        Route::post('/login/passkey', [LoginController::class, 'passkey'])->name('login.passkey');
        Route::post('/login/2fa/passkey', [TwoFactorLoginController::class, 'passkey'])->name('login.2fa.passkey');
    });
});

Route::get('/login/back/{path}', SignInBackController::class)->where('path', '[A-Za-z0-9_][A-Za-z0-9_./-]{0,199}')->name('login.back');

Route::post('/logout', [LoginController::class, 'destroy'])->middleware(['auth', 'doxland.session'])->name('logout');

Route::middleware(['auth', 'doxland.session'])->group(static function (): void {
    Route::get('/inbox', [InboxController::class, 'index'])->name('inbox');
    Route::get('/inbox/after/{cursor}', [InboxController::class, 'index'])->name('inbox.after');
    Route::post('/inbox/read', [InboxController::class, 'read'])->name('inbox.read');
    Route::get('/inbox/count', [InboxController::class, 'count'])->name('inbox.count');
});

Route::middleware(['auth', 'doxland.session'])->prefix('account')->name('account.')->group(static function (): void {
    Route::get('/', [ProfileController::class, 'show'])->name('show');
    Route::post('/profile', [ProfileController::class, 'update'])->name('profile');
    Route::get('/reauth', [ReauthController::class, 'show'])->name('reauth');
    Route::post('/reauth', [ReauthController::class, 'store'])->name('reauth.store');
    Route::get('/2fa', [TwoFactorController::class, 'show'])->name('2fa');
    Route::get('/sessions', [SessionController::class, 'index'])->name('sessions');
    Route::get('/api-keys', [ApiKeyController::class, 'index'])->name('api_keys');
    Route::get('/pastes', [OwnPastesController::class, 'index'])->name('pastes');
    Route::get('/pastes/after/{cursor}', [OwnPastesController::class, 'index'])->name('pastes.after');
    Route::get('/collections', [CollectionController::class, 'index'])->name('collections');
    Route::get('/collections/after/{cursor}', [CollectionController::class, 'index'])->name('collections.after');
    Route::get('/collections/new', [CollectionController::class, 'create'])->name('collections.new');
    Route::post('/collections/new', [CollectionController::class, 'store'])->name('collections.store');
    Route::get('/collections/{id}', [CollectionController::class, 'show'])->name('collections.show');
    Route::get('/collections/{id}/page/{n}', [CollectionController::class, 'show'])->name('collections.page')->where('n', '[2-9]|10');
    Route::post('/collections/{id}', [CollectionController::class, 'update'])->name('collections.update');
    Route::post('/collections/{id}/items', [CollectionController::class, 'add'])->name('collections.items');
    Route::post('/collections/{id}/items/{paste}/move', [CollectionController::class, 'move'])->name('collections.items.move')->where('paste', '[0-9A-Za-z]{12}');
    Route::post('/collections/{id}/items/{paste}/remove', [CollectionController::class, 'remove'])->name('collections.items.remove')->where('paste', '[0-9A-Za-z]{12}');
    Route::get('/bookmarks', [LibraryController::class, 'bookmarks'])->name('bookmarks');
    Route::get('/bookmarks/after/{cursor}', [LibraryController::class, 'bookmarks'])->name('bookmarks.after');
    Route::get('/appeals', [LibraryController::class, 'appeals'])->name('appeals');
    Route::get('/appeals/after/{cursor}', [LibraryController::class, 'appeals'])->name('appeals.after');
    Route::get('/rank', [RankController::class, 'show'])->name('rank');
    Route::get('/rank/orders', [RankController::class, 'orders'])->name('rank.orders');
    Route::get('/rank/orders/after/{cursor}', [RankController::class, 'orders'])->name('rank.orders.after');
    Route::get('/rank/credit', [RankController::class, 'credit'])->name('rank.credit');
    Route::get('/rank/credit/after/{cursor}', [RankController::class, 'credit'])->name('rank.credit.after');
    Route::get('/telegram', [TelegramController::class, 'show'])->name('telegram');
    Route::get('/telegram/state', [TelegramController::class, 'state'])->name('telegram.state');
    Route::post('/telegram/unlink', [TelegramController::class, 'unlink'])->name('telegram.unlink');
    Route::post('/telegram/visibility', [TelegramController::class, 'visibility'])->name('telegram.visibility');
    Route::get('/telegram/widget', [TelegramController::class, 'widget'])->name('telegram.widget');
    Route::get('/showcase', [ShowcaseController::class, 'show'])->name('showcase');
    Route::post('/showcase/bio', [ShowcaseController::class, 'bio'])->name('showcase.bio');
    Route::post('/showcase/bio/delete', [ShowcaseController::class, 'deleteBio'])->name('showcase.bio.delete');
    Route::post('/showcase/pins', [ShowcaseController::class, 'pins'])->name('showcase.pins');
    Route::post('/showcase/banner', [ShowcaseController::class, 'banner'])->name('showcase.banner');
    Route::post('/showcase/banner/delete', [ShowcaseController::class, 'deleteBanner'])->name('showcase.banner.delete');
    Route::get('/notifications', [NotificationsController::class, 'show'])->name('notifications');
    Route::post('/notifications', [NotificationsController::class, 'update'])->name('notifications.update');
    Route::get('/security', [SecurityController::class, 'show'])->name('security');
    Route::get('/blocked', [BlockedController::class, 'index'])->name('blocked');
    Route::get('/blocked/after/{cursor}', [BlockedController::class, 'index'])->name('blocked.after');
    Route::get('/badges', [BadgesController::class, 'show'])->name('badges');
    Route::post('/style', [ProfileController::class, 'style'])->name('style');
    Route::middleware(['doxland.messages'])->group(static function (): void {
        Route::get('/messages', [MessageSettingsController::class, 'show'])->name('messages');
        Route::post('/messages', [MessageSettingsController::class, 'save'])->name('messages.update');
        Route::post('/messages/devices/{uuid}/remove', [MessageSettingsController::class, 'removeDevice'])->name('messages.devices.remove');
    });
    Route::get('/keyring/wrap', [KeyringController::class, 'wrap'])->name('keyring.wrap');
    Route::get('/friends', [FriendsController::class, 'settings'])->name('friends');
    Route::post('/friends', [FriendsController::class, 'save'])->name('friends.update');
    Route::get('/crew', [CrewController::class, 'show'])->name('crew');
    Route::post('/crew', [CrewController::class, 'save'])->name('crew.update');
    Route::middleware(['doxland.passkeys'])->group(static function (): void {
        Route::get('/passkeys', [PasskeyController::class, 'index'])->name('passkeys');
        Route::post('/reauth/passkey', [ReauthController::class, 'passkey'])->name('reauth.passkey');
        Route::middleware(['doxland.reauth'])->group(static function (): void {
            Route::post('/passkeys', [PasskeyController::class, 'store'])->name('passkeys.store');
            Route::post('/passkeys/{uuid}/rename', [PasskeyController::class, 'rename'])->name('passkeys.rename');
            Route::post('/passkeys/{uuid}/passwordless', [PasskeyController::class, 'passwordless'])->name('passkeys.passwordless');
            Route::post('/passkeys/{uuid}/delete', [PasskeyController::class, 'destroy'])->name('passkeys.destroy');
        });
    });

    Route::middleware(['doxland.reauth'])->group(static function (): void {
        Route::get('/password', [PasswordController::class, 'show'])->name('password');
        Route::post('/password', [PasswordController::class, 'update'])->name('password.update');
        Route::post('/2fa/enable', [TwoFactorController::class, 'enable'])->name('2fa.enable');
        Route::get('/2fa/qr.svg', [TwoFactorController::class, 'qr'])->name('2fa.qr');
        Route::post('/2fa/confirm', [TwoFactorController::class, 'confirm'])->name('2fa.confirm');
        Route::post('/2fa/disable', [TwoFactorController::class, 'disable'])->name('2fa.disable');
        Route::post('/2fa/recovery-codes', [TwoFactorController::class, 'recoveryCodes'])->name('2fa.recovery');
        Route::post('/sessions/revoke-others', [SessionController::class, 'revokeOthers'])->name('sessions.revoke_others');
        Route::post('/sessions/revoke-all', [SessionController::class, 'revokeAll'])->name('sessions.revoke_all');
        Route::post('/sessions/{uuid}/revoke', [SessionController::class, 'revoke'])->name('sessions.revoke');
        Route::post('/api-keys', [ApiKeyController::class, 'store'])->name('api_keys.store');
        Route::post('/api-keys/{uuid}/revoke', [ApiKeyController::class, 'revoke'])->name('api_keys.revoke');
        Route::get('/delete', [DeleteAccountController::class, 'show'])->name('delete');
        Route::post('/delete', [DeleteAccountController::class, 'destroy'])->name('destroy');
        Route::post('/collections/{id}/delete', [CollectionController::class, 'destroy'])->name('collections.destroy');
        Route::post('/telegram/link', [TelegramController::class, 'link'])->name('telegram.link');
        Route::post('/telegram/widget', [TelegramController::class, 'widgetStore'])->name('telegram.widget.store');
    });
});
