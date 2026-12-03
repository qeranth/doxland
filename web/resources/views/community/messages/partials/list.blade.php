@use('App\View\NameRef')
@use('App\View\Rows')
@use('App\View\When')
@use('Carbon\CarbonImmutable')
@php
    $dmRows = Rows::items($dmRequests ? ($requests ?? []) : ($conversations ?? []));
    $dmRequestCount = is_int(data_get($counts ?? null, 'requests')) ? (int) data_get($counts, 'requests') : 0;
@endphp
<div class="panel cm-page dm-page" data-messages-index data-list="{{ $dmRequests ? 'requests' : 'chats' }}">
<h2>{{ __('community.messages.title') }}</h2>
<x-tabs class="dm-tabs" set="messages" :label="__('community.messages.title')" :items="[
    ['label' => __('community.messages.tabs.chats'), 'url' => url('/messages'), 'current' => ! $dmRequests],
    ['label' => trim(__('community.messages.tabs.requests', ['count' => $dmRequestCount > 0 ? $dmRequestCount : ''])), 'url' => url('/messages/requests'), 'current' => $dmRequests],
]" />
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
@if ($dmRows === [])
<x-empty :text="$dmRequests ? __('community.messages.requests_empty') : __('community.messages.empty')" />
@else
<ol class="plist dm-list" aria-label="{{ $dmRequests ? __('community.messages.tabs.requests', ['count' => '']) : __('community.messages.tabs.chats') }}">
@foreach ($dmRows as $dmRow)
@php
    $dmWith = NameRef::from(data_get($dmRow, 'with'));
    $dmUnread = data_get($dmRow, 'unread') === true || (is_int(data_get($dmRow, 'unread')) && data_get($dmRow, 'unread') > 0);
    $dmActivity = data_get($dmRow, 'activity');
    $dmPeer = data_get($dmRow, 'peer');
    $dmPeer = is_string($dmPeer) && preg_match('/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/', $dmPeer) === 1 ? $dmPeer : null;
@endphp
@if ($dmWith !== null)
<li @class(['dm-unread' => $dmUnread]) data-dm-row @if ($dmPeer !== null) data-peer="{{ $dmPeer }}" @endif>
<a class="t" href="{{ url('/messages/'.$dmWith->username) }}"><x-name :user="$dmWith" context="dm" :link="false" />@if ($dmUnread) <span class="dm-unread-tag">{{ __('community.messages.unread') }}</span>@endif</a>
<p class="m"><bdi class="dm-preview" dir="auto" data-dm-preview></bdi>@if ($dmActivity instanceof CarbonImmutable) <bdi>{{ When::html($dmActivity) }}</bdi>@endif</p>
@if ($dmRequests)
<div class="actions dm-request-acts">
<form method="post" action="{{ url('/messages/'.$dmWith->username.'/accept') }}">@csrf<x-button>{{ __('community.messages.accept') }}</x-button></form>
<form method="post" action="{{ url('/messages/'.$dmWith->username.'/decline') }}">@csrf<input type="hidden" name="confirm" value="1"><x-button>{{ __('community.messages.decline') }}</x-button></form>
<form method="post" action="{{ route('user.block', ['username' => $dmWith->username]) }}">@csrf<input type="hidden" name="confirm" value="1"><x-button :danger="true">{{ __('community.messages.block') }}</x-button></form>
<a href="{{ url('/messages/'.$dmWith->username.'/report') }}">[&nbsp;{{ __('community.messages.report') }}&nbsp;]</a>
</div>
@endif
</li>
@endif
@endforeach
</ol>
@endif
@if (($next ?? null) !== null)
<div class="list-foot">
<x-pager :next="$next" />
</div>
@endif
<p class="actions"><a class="btn primary" href="{{ url('/messages/new') }}">[&nbsp;{{ __('community.messages.new') }}&nbsp;]</a></p>
</div>
