@php
    $items = [
        'pastes' => [route('account.pastes'), __('account.nav.my_pastes')],
        'bookmarks' => [route('account.bookmarks'), __('account.nav.bookmarks')],
        'collections' => [route('account.collections'), __('account.nav.collections')],
        'appeals' => [route('account.appeals'), __('account.nav.appeals')],
    ];
@endphp
<nav class="panel-filter acct-subtabs" aria-label="{{ __('account.nav.pastes_label') }}">
<ul>
@foreach ($items as $key => [$url, $label])
<li><a href="{{ $url }}" @if ($current === $key) aria-current="page" @endif>[&nbsp;{{ $label }}&nbsp;]</a></li>
@endforeach
</ul>
</nav>
