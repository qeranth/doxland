@use('App\View\NameRef')
@use('App\View\Rows')
@use('App\View\When')
@use('Carbon\CarbonImmutable')
@php
    $friendRows = [];
    foreach (Rows::items($items ?? []) as $friendItem) {
        $friendRef = NameRef::from(data_get($friendItem, 'user'));
        $friendDay = data_get($friendItem, $friendsTab === 'friends' ? 'since_day' : 'created_day');
        if ($friendRef !== null) {
            $friendRows[] = ['ref' => $friendRef, 'day' => is_string($friendDay) && preg_match('/\A20[0-9]{2}-[01][0-9]-[0-3][0-9]\z/', $friendDay) === 1 ? CarbonImmutable::createFromFormat('!Y-m-d', $friendDay, 'UTC') : null];
        }
    }
    $friendRequests = is_int(data_get($counts ?? null, 'requests')) ? max(0, (int) data_get($counts, 'requests')) : 0;
    $friendLabel = ['friends' => 'community.friends.label', 'requests' => 'community.friends.requests_label', 'sent' => 'community.friends.sent_label'][$friendsTab];
    $friendEmpty = ['friends' => 'community.friends.empty', 'requests' => 'community.friends.requests_empty', 'sent' => 'community.friends.sent_empty'][$friendsTab];
    $friendBack = ['friends' => 'friends', 'requests' => 'friends.requests', 'sent' => 'friends.sent'][$friendsTab];
@endphp
<div class="panel cm-page dm-page" data-friends="{{ $friendsTab }}">
<h2>{{ __('community.friends.title') }}</h2>
<x-tabs class="dm-tabs" set="friends" :label="__('community.friends.title')" :items="[
    ['label' => __('community.friends.tabs.friends'), 'url' => url('/friends'), 'current' => $friendsTab === 'friends'],
    ['label' => trim(__('community.friends.tabs.requests', ['count' => $friendRequests > 0 ? $friendRequests : ''])), 'url' => url('/friends/requests'), 'current' => $friendsTab === 'requests'],
    ['label' => __('community.friends.tabs.sent'), 'url' => url('/friends/sent'), 'current' => $friendsTab === 'sent'],
]" />
@if ($friendRows === [])
<x-empty :text="__($friendEmpty)" />
@else
<ol class="plist crew-members" aria-label="{{ __($friendLabel) }}">
@foreach ($friendRows as $friendRow)
@php($friendName = $friendRow['ref']->username)
<li{{ NameRef::rowClass($friendRow['ref']) }}>
<p class="crew-member"><x-name :user="$friendRow['ref']" context="list" />@if ($friendRow['day'] instanceof CarbonImmutable) <span class="meta">{{ __($friendsTab === 'friends' ? 'community.friends.since' : 'community.friends.asked', ['date' => When::date($friendRow['day'])]) }}</span>@endif</p>
<div class="actions">
@if ($friendsTab === 'friends')
<a href="{{ url('/messages/'.$friendName) }}">[&nbsp;{{ __('community.friends.message') }}&nbsp;]</a>
<x-menu :label="__('common.menu.more')" :hint="__('public.profile.more_hint', ['name' => $friendName])">
<li class="js-only"><button type="button" class="linkish" data-friend-safety data-user="{{ $friendName }}">{{ __('community.friends.safety') }}</button></li>
<li><form method="post" action="{{ url('/friends/'.$friendName.'/remove') }}">@csrf<input type="hidden" name="back" value="{{ $friendBack }}"><input type="hidden" name="confirm" value="1"><button type="submit" class="linkish" data-confirm="{{ __('community.friends.remove_confirm', ['name' => $friendName]) }}">{{ __('community.friends.remove') }}</button></form></li>
<li class="sep" role="separator"></li>
<li><form method="post" action="{{ route('user.block', ['username' => $friendName]) }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('public.profile.block_confirm', ['name' => $friendName]) }}">{{ __('public.profile.block') }}</button></form></li>
</x-menu>
@elseif ($friendsTab === 'requests')
<form method="post" action="{{ url('/friends/'.$friendName.'/accept') }}">@csrf<input type="hidden" name="back" value="{{ $friendBack }}"><x-button :primary="true">{{ __('community.friends.accept_short') }}</x-button></form>
<form method="post" action="{{ url('/friends/'.$friendName.'/decline') }}">@csrf<input type="hidden" name="back" value="{{ $friendBack }}"><x-button>{{ __('community.friends.decline') }}</x-button></form>
@else
<form method="post" action="{{ url('/friends/'.$friendName.'/cancel') }}">@csrf<input type="hidden" name="back" value="{{ $friendBack }}"><x-button>{{ __('community.friends.cancel') }}</x-button></form>
@endif
</div>
</li>
@endforeach
</ol>
@endif
@if (($next ?? null) !== null)
<div class="list-foot">
<x-pager :next="$next" />
</div>
@endif
@if ($friendsTab === 'friends' && in_array($visibility ?? null, ['me', 'friends', 'everyone'], true))
<p class="meta">{{ __('community.friends.visible_to', ['who' => __('community.friends.who.'.$visibility)]) }} <a class="nowrap" href="{{ url('/account/friends') }}">[&nbsp;{{ __('community.friends.change') }}&nbsp;]</a></p>
@endif
</div>
