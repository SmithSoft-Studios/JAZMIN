package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;

/**
 * A page of the document that only a shared file's groups' keys know of (spec 6.8): a tab viewers show after the
 * document's own pages, by {@link #order}. The page is the stored file it is set on with {@link FileSpec#page}.
 *
 * <pre>{@code
 * writer.file(FileSpec.path("report.html").type("text/html").groups("staff")
 *         .page(GroupPage.title("Report").order(2)), bytes);
 * }</pre>
 */
public final class GroupPage {
    private final String title;
    private String online;
    private String table;
    private Map<String, Object> pdf;
    private Map<String, Boolean> actions;
    private Integer order;

    private GroupPage(String title) {
        this.title = Objects.requireNonNull(title, "title");
    }

    /** A page with this tab title: 1 or more characters. */
    public static GroupPage title(String title) {
        return new GroupPage(title);
    }

    /** Whether the page needs the network (over the document's): "required" or "optional". */
    public GroupPage online(String mode) {
        this.online = mode;
        return this;
    }

    /** The table the page's queries read when they name none. */
    public GroupPage table(String name) {
        this.table = name;
        return this;
    }

    /** Page settings for this page's PDFs, over the document's: format, landscape, margin, scale, printBackground, preferCSSPageSize. */
    public GroupPage pdf(Map<String, Object> settings) {
        this.pdf = settings;
        return this;
    }

    /** The page's buttons, over the file's own actions: {@code Map.of("print", true, "pdf", false, "image", true)}. */
    public GroupPage actions(Map<String, Boolean> actions) {
        this.actions = actions;
        return this;
    }

    /** Its place among the tabs, after the document's pages; pages without one come last, then by path. */
    public GroupPage order(int order) {
        this.order = order;
        return this;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("title", title);
        if (online != null) {
            members.put("online", online);
        }
        if (table != null) {
            members.put("table", table);
        }
        if (pdf != null) {
            members.put("pdf", pdf);
        }
        if (actions != null) {
            members.put("actions", actions);
        }
        if (order != null) {
            members.put("order", order);
        }
        return members;
    }
}
