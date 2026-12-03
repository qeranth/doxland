@php
    $friendState = in_array(data_get($friend ?? null, 'state'), ['none', 'sent', 'received', 'friends'], true) ? data_get($friend, 'state') : 'none';
    $friendCan = data_get($friend ?? null, 'can_request') === true;
    $friendLabels = [
        'none' => __('community.friends.add'),
        'sent' => __('community.friends.sent_state').' v',
        'received' => __('community.friends.accept'),
        'friends' => __('community.friends.friends_state').' v',
    ];
    $friendSet = static function (string $current) use ($friendLabels): string {
        $html = '<span class="w-set">';
        foreach ($friendLabels as $key => $label) {
            $html .= '<span'.($key === $current ? '' : ' aria-hidden="true"').'>[&nbsp;'.e($label).'&nbsp;]</span>';
        }

        return $html.'</span>';
    };
    $friendForm = static fn (string $action): string => url('/friends/'.$friendUser.'/'.$action);
@endphp
@if ($friendState !== 'none' || $friendCan)
<div class="friend-box" data-friends-box data-user="{{ $friendUser }}" data-state="{{ $friendState }}">
<form method="post" action="{{ $friendForm('request') }}" data-friend-state="none" @if ($friendState !== 'none') hidden @endif>@csrf<input type="hidden" name="back" value="user.show"><button type="submit" class="btn" data-friend="request" data-state="none" data-user="{{ $friendUser }}">{!! $friendSet('none') !!}</button></form>
<details class="menu" data-friend-state="sent" @if ($friendState !== 'sent') hidden @endif>
<summary aria-haspopup="true">{!! $friendSet('sent') !!}</summary>
<ul class="menu-list">
<li><form method="post" action="{{ $friendForm('cancel') }}">@csrf<input type="hidden" name="back" value="user.show"><button type="submit" class="linkish" data-friend="cancel" data-state="sent" data-user="{{ $friendUser }}">{{ __('community.friends.cancel') }}</button></form></li>
</ul>
</details>
<span class="act" data-friend-state="received" @if ($friendState !== 'received') hidden @endif><form method="post" action="{{ $friendForm('accept') }}">@csrf<input type="hidden" name="back" value="user.show"><button type="submit" class="btn primary" data-friend="accept" data-state="received" data-user="{{ $friendUser }}">{!! $friendSet('received') !!}</button></form> <form method="post" action="{{ $friendForm('decline') }}">@csrf<input type="hidden" name="back" value="user.show"><button type="submit" class="btn" data-friend="decline" data-state="received" data-user="{{ $friendUser }}">[&nbsp;{{ __('community.friends.decline') }}&nbsp;]</button></form></span>
<details class="menu" data-friend-state="friends" @if ($friendState !== 'friends') hidden @endif>
<summary aria-haspopup="true">{!! $friendSet('friends') !!}</summary>
<ul class="menu-list">
<li><form method="post" action="{{ $friendForm('remove') }}">@csrf<input type="hidden" name="back" value="user.show"><input type="hidden" name="confirm" value="1"><button type="submit" class="linkish" data-friend="remove" data-state="friends" data-user="{{ $friendUser }}" data-confirm="{{ __('community.friends.remove_confirm', ['name' => $friendUser]) }}">{{ __('community.friends.remove') }}</button></form></li>
</ul>
</details>
</div>
@endif
