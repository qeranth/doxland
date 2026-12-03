@use('App\View\When')
@use('App\View\Panel\Identity')
@php
    $identity = Identity::of(request());
    $section ??= null;
    $tabs = [
        'overview' => ['url' => route('account.show'), 'label' => __('account.nav.overview')],
        'pastes' => ['url' => route('account.pastes'), 'label' => __('account.nav.pastes')],
        'profile' => ['url' => route('account.showcase'), 'label' => __('account.nav.profile')],
        'notifications' => ['url' => route('account.notifications'), 'label' => __('account.nav.notifications')],
        'security' => ['url' => route('account.security'), 'label' => __('account.nav.security')],
    ];
    $more = [
        'messages' => ['url' => url('/account/messages'), 'label' => __('account.nav.messages')],
        'friends' => ['url' => url('/account/friends'), 'label' => __('account.nav.friends')],
        'crew' => ['url' => url('/account/crew'), 'label' => __('account.nav.crew')],
        'telegram' => ['url' => route('account.telegram'), 'label' => __('account.nav.telegram')],
        'rank' => ['url' => route('account.rank'), 'label' => __('account.nav.rank')],
        'badges' => ['url' => route('account.badges'), 'label' => __('account.nav.badges')],
        'blocked' => ['url' => route('account.blocked'), 'label' => __('account.nav.blocked')],
        'api_keys' => ['url' => route('account.api_keys'), 'label' => __('account.nav.api_keys')],
        'appeals' => ['url' => route('account.appeals'), 'label' => __('account.nav.appeals')],
        'delete' => ['url' => route('account.delete'), 'label' => __('account.nav.delete'), 'danger' => true],
    ];
    $tab = match ($section) {
        'bookmarks', 'collections', 'pastes', 'appeals' => 'pastes',
        'two_factor', 'sessions', 'passkeys', 'password', 'security' => 'security',
        default => $section,
    };
@endphp
<div class="panel-head acct-head">
<h2>{{ __('account.title') }}</h2>
@if ($identity !== null)
<p class="acct-id"><bdi class="acct-name">{{ $identity->username }}</bdi><x-rank-badge :rank="$identity->rank" /> <span class="meta">· {{ __('account.overview.joined', ['date' => When::date($identity->joined)]) }}</span> <a class="act" href="{{ route('user.show', ['username' => $identity->username]) }}">[&nbsp;{{ __('account.overview.view_profile') }}&nbsp;]</a></p>
@endif
<x-panel.tabs set="account" :label="__('account.nav.label')" :items="$tabs" :more="$more" :current="$tab" :narrow="['notifications', 'security']" />
</div>
