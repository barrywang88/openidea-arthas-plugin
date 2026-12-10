package com.wumart.scm.framework.core.arch.service.contract;

import java.util.Date;
import java.util.List;
import com.wumart.scm.framework.core.support.query.PageRequest;

public abstract class BaseQuery extends PageRequest {
    private Long id;
    private Long creatorId;
    private Date createdTime;
    private Long lastModifierId;
    private Date lastModifiedTime;
    private Integer deleted;
    private List<String> selectedColumnList;
    private List<String> groupByFieldList;
    private List<String> orderByFieldList;
    private List<OrderByEntry> orderByFields;
    private boolean toIgnoreIdSorting;
    private boolean enableWildcard;
    private Long anyValueLong;
    private String anyValueStr;
    private boolean ignorePage;
    private boolean ignoreCount;
    private String forceIndex;
    private Long timeout;
    private List<String> distinctColumnList;

    public static class OrderByEntry {
        private String field;
        private OrderType orderType;
    }

    public enum OrderType {
        Asc,
        Desc
    }
}
