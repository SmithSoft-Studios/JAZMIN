package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * A file to store inside a JAZMIN file: its path there, and what it is given.
 *
 * <pre>{@code
 * writer.file(FileSpec.path("docs/terms.pdf").type("application/pdf").lock("board"), bytes);
 * }</pre>
 */
public final class FileSpec {
    private final String path;
    private String type;
    private List<String> groups;
    private boolean allGroups;
    private Map<String, Boolean> actions;
    private Map<String, Object> pdf;
    private Map<String, ? extends Map<String, ?>> groupActions;
    private GroupPage page;
    private String lock;

    private FileSpec(String path) {
        this.path = Objects.requireNonNull(path, "path");
    }

    public static FileSpec path(String path) {
        return new FileSpec(path);
    }

    /** Its media type, such as "text/html". */
    public FileSpec type(String mediaType) {
        this.type = mediaType;
        return this;
    }

    /** The file groups whose keys read it. */
    public FileSpec groups(String... groups) {
        this.groups = List.of(groups);
        this.allGroups = false;
        return this;
    }

    /** Every key reads it. */
    public FileSpec allGroups() {
        this.groups = null;
        this.allGroups = true;
        return this;
    }

    /** What viewers may do with it: {@code Map.of("save", false)}. */
    public FileSpec actions(Map<String, Boolean> actions) {
        this.actions = actions;
        return this;
    }

    /** Page settings for PDFs made of it: format, landscape, margin, scale, printBackground, preferCSSPageSize. */
    public FileSpec pdf(Map<String, Object> settings) {
        this.pdf = settings;
        return this;
    }

    /**
     * Shared files: actions for some of the file's groups, instead of {@link #actions} for those groups (spec 6.8).
     * Each entry maps a group name (one of {@link #groups}) to its own actions, the same shape as {@code actions}
     * with {@code pdf} inside (a boolean or page settings): {@code Map.of("staff", Map.of("save", false), "board",
     * Map.of("print", true))}. A key that sees the file through several groups may do what any of them allows.
     */
    public FileSpec groupActions(Map<String, ? extends Map<String, ?>> groupActions) {
        this.groupActions = groupActions;
        return this;
    }

    /** Shared files: the file is a page of the document that only its groups' keys know of (spec 6.8). */
    public FileSpec page(GroupPage page) {
        this.page = page;
        return this;
    }

    /** The id of the lock that must be opened before it is read. */
    public FileSpec lock(String id) {
        this.lock = id;
        return this;
    }

    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("path", path);
        if (type != null) {
            members.put("type", type);
        }
        if (allGroups) {
            members.put("groups", "*");
        } else if (groups != null) {
            members.put("groups", groups);
        }
        if (actions != null) {
            members.put("actions", actions);
        }
        if (pdf != null) {
            members.put("pdf", pdf);
        }
        if (groupActions != null) {
            members.put("groupActions", groupActions);
        }
        if (lock != null) {
            members.put("lock", lock);
        }
        if (page != null) {
            members.put("page", page.members());
        }
        return Json.write(members);
    }
}
