package io.seedpipe.tv;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;

import java.util.ArrayList;
import java.util.List;

/**
 * Buttons side by side that continue on another line when they outgrow the width, so none is cut
 * off or squeezed however long the labels are ({@link Wrap}). D-pad Down goes through the lines
 * and then to {@link #below}, and Up from there comes back to the last line.
 */
final class ButtonRows extends ViewGroup {
    private final int gap;
    private final int buttonHeight;
    private final List<View> shown = new ArrayList<>();
    private int[] lines = new int[0];
    private View below;

    ButtonRows(Context context, int gap, int buttonHeight) {
        super(context);
        this.gap = gap;
        this.buttonHeight = buttonHeight;
        setClipChildren(false);
    }

    void add(View button) {
        if (button.getId() == NO_ID) button.setId(View.generateViewId());
        addView(button, new LayoutParams(LayoutParams.WRAP_CONTENT, buttonHeight));
    }

    /** The view under the buttons, for D-pad focus. */
    void below(View view) {
        if (view.getId() == NO_ID) view.setId(View.generateViewId());
        below = view;
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int room = MeasureSpec.getMode(widthSpec) == MeasureSpec.UNSPECIFIED ? Integer.MAX_VALUE / 2 : MeasureSpec.getSize(widthSpec);
        shown.clear();
        for (int i = 0; i < getChildCount(); i++) {
            if (getChildAt(i).getVisibility() != GONE) shown.add(getChildAt(i));
        }
        int[] widths = new int[shown.size()];
        for (int i = 0; i < widths.length; i++) {
            View child = shown.get(i);
            child.measure(MeasureSpec.makeMeasureSpec(room, MeasureSpec.AT_MOST),
                    MeasureSpec.makeMeasureSpec(buttonHeight, MeasureSpec.EXACTLY));
            widths[i] = child.getMeasuredWidth();
        }
        lines = Wrap.lines(widths, gap, room);
        int count = widths.length == 0 ? 0 : lines[widths.length - 1] + 1;
        int widest = 0;
        for (int i = 0, x = 0; i < widths.length; i++) {
            x = i > 0 && lines[i] == lines[i - 1] ? x + gap + widths[i] : widths[i];
            widest = Math.max(widest, x);
        }
        setMeasuredDimension(resolveSize(widest, widthSpec), count * buttonHeight + Math.max(0, count - 1) * gap);
    }

    @Override
    protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        int x = 0;
        for (int i = 0; i < shown.size(); i++) {
            if (i > 0 && lines[i] != lines[i - 1]) x = 0;
            View child = shown.get(i);
            int y = lines[i] * (buttonHeight + gap);
            child.layout(x, y, x + child.getMeasuredWidth(), y + buttonHeight);
            x += child.getMeasuredWidth() + gap;
        }
        linkFocus();
    }

    /** Focus search picks whatever is nearest the button's centre; go to each line's first instead. */
    private void linkFocus() {
        int next = below == null ? NO_ID : below.getId();
        for (int end = shown.size(); end > 0; ) {
            int start = end - 1;
            while (start > 0 && lines[start - 1] == lines[end - 1]) start--;
            for (int i = start; i < end; i++) shown.get(i).setNextFocusDownId(next);
            if (end == shown.size() && below != null) below.setNextFocusUpId(shown.get(start).getId());
            next = shown.get(start).getId();
            end = start;
        }
    }
}
